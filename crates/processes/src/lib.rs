//! Windows process enumeration. A partial snapshot is an error, never a clean process list.

use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    Security::{
        Cryptography::{
            CERT_ISSUER_SERIAL_NUMBER, CERT_NAME_ATTR_TYPE,
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_FORMAT_FLAG_BINARY,
            CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO, CMSG_SIGNER_INFO_PARAM, CertCloseStore,
            CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW,
            CryptMsgClose, CryptMsgGetParam, CryptQueryObject, HCERTSTORE, PKCS_7_ASN_ENCODING,
            X509_ASN_ENCODING,
        },
        WinTrust::{
            WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
            WTD_CHOICE_FILE, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
            WTD_UI_NONE, WinVerifyTrustEx,
        },
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Memory::{GetProcessHeap, HeapCompact},
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
            QueryFullProcessImageNameW, TerminateProcess, WaitForMultipleObjects,
        },
    },
};

/// Lists the executable image name and PID of each process in a Windows snapshot.
///
/// # Errors
///
/// Returns the OS error if the process snapshot cannot be created or enumerated.
pub fn process_snapshot() -> io::Result<Vec<(String, u32)>> {
    collect_entries(None, |image, pid, _| (image, pid))
}

/// Lists processes whose image matches `images` (case-insensitive).
///
/// # Errors
///
/// Returns the OS error if the process snapshot cannot be created or enumerated.
pub fn process_snapshot_matching(images: &[&str]) -> io::Result<Vec<(String, u32)>> {
    collect_entries(Some(images), |image, pid, _| (image, pid))
}

/// Lists matching processes with their executable path and parent PID.
/// The path is empty when unqueryable. Callers that terminate must verify it:
/// a renamed binary can spoof a name alone.
///
/// # Errors
///
/// Returns the OS error if the process snapshot cannot be created or enumerated.
pub fn process_snapshot_with_paths_matching(
    images: &[&str],
) -> io::Result<Vec<(String, u32, PathBuf, u32)>> {
    collect_entries(Some(images), |image, pid, parent| {
        let path = executable_path(pid);
        (image, pid, path, parent)
    })
}

/// Releases free blocks at the top of the process heap back to the OS.
/// Rust allocations are non-movable; this only coalesces/decommits free space.
pub fn compact_process_heap() {
    // SAFETY: GetProcessHeap returns the process heap handle (no close needed);
    // HeapCompact with flags 0 is documented safe for any heap handle.
    let heap = unsafe { GetProcessHeap() };
    if !heap.is_null() {
        let _ = unsafe { HeapCompact(heap, 0) };
    }
}

fn executable_path(pid: u32) -> PathBuf {
    // SAFETY: PROCESS_QUERY_LIMITED_INFORMATION is the minimal right for
    // QueryFullProcessImageNameW; the handle is closed once below.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return PathBuf::new();
    }
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut buffer = [0u16; 1024];
    let mut len = u32::try_from(buffer.len()).unwrap_or(0);
    // SAFETY: handle is valid, buffer/len point at writable storage.
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), std::ptr::addr_of_mut!(len))
    };
    if ok == 0 {
        return PathBuf::new();
    }
    PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Terminates each PID directly; an already-exited PID counts as success.
///
/// # Errors
///
/// Returns the first termination failure; every PID is still attempted.
pub fn terminate_pids(pids: &[u32]) -> io::Result<()> {
    let mut failure = None;
    for pid in pids {
        if *pid == 0 {
            continue;
        }
        if let Err(error) = terminate_pid(*pid)
            && failure.is_none()
        {
            failure = Some(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn terminate_pid(pid: u32) -> io::Result<()> {
    // SAFETY: PROCESS_TERMINATE is the minimal right for TerminateProcess; the
    // handle is closed exactly once. A PID that exited between the snapshot
    // and here fails OpenProcess with ERROR_INVALID_PARAMETER: that is the
    // desired end state, so it counts as success.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER.cast_signed()) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: handle is valid and owned; TerminateProcess does not consume it.
    let terminated = unsafe { TerminateProcess(handle, 1) };
    if terminated == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Waits until every PID has exited or `timeout` elapses; true when all are gone.
/// Already-exited PIDs count as gone; unopenable handles return false (polling fallback).
#[must_use]
pub fn wait_processes_exited(pids: &[u32], timeout: std::time::Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut handles: Vec<OwnedHandle> = Vec::new();
    for pid in pids {
        if *pid == 0 {
            continue;
        }
        // SAFETY: SYNCHRONIZE is the minimal right for waiting; each handle is
        // owned by the guard vec and closed when it drops.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, *pid) };
        if handle.is_null() {
            if io::Error::last_os_error().raw_os_error()
                == Some(ERROR_INVALID_PARAMETER.cast_signed())
            {
                continue;
            }
            return false;
        }
        // SAFETY: a fresh OpenProcess handle, owned exactly once by the guard.
        handles.push(unsafe { OwnedHandle::from_raw_handle(handle) });
    }
    if handles.is_empty() {
        return true;
    }
    let mut all_exited = true;
    // WaitForMultipleObjects accepts at most 64 handles per call.
    for chunk in handles.chunks(64) {
        // One deadline for all chunks; 0 remaining polls without blocking.
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout_ms = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
        let raw: Vec<_> = chunk.iter().map(OwnedHandle::as_raw_handle).collect();
        let count = u32::try_from(raw.len()).unwrap_or(u32::MAX);
        // SAFETY: raw holds valid open handles for this call only.
        let rc = unsafe { WaitForMultipleObjects(count, raw.as_ptr(), 1, timeout_ms) };
        if rc != 0 {
            all_exited = false;
            break;
        }
    }
    all_exited
}

/// True when `path` has a valid embedded signature whose signer organization is `organization`.
/// Revocation is checked; any failure is false: callers must refuse to run the file.
#[must_use]
pub fn authenticode_signer_is(path: &Path, organization: &str) -> bool {
    verify_trust(path) && signer_organization_is(path, organization)
}

// windows-sys constant differs; WinVerifyTrust reads the SDK literal.
const WTD_USE_IE4_TRUST_FLAG_SDK: u32 = 0x100;

fn verify_trust(path: &Path) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: u32::try_from(std::mem::size_of::<WINTRUST_FILE_INFO>()).unwrap_or(0),
        pcwszFilePath: wide.as_ptr(),
        hFile: INVALID_HANDLE_VALUE,
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: u32::try_from(std::mem::size_of::<WINTRUST_DATA>()).unwrap_or(0),
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: std::ptr::addr_of_mut!(file_info),
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_USE_IE4_TRUST_FLAG_SDK,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: data/file_info are fully initialized and outlive the call; the
    // wide path is NUL-terminated; WTD_UI_NONE needs no window handle.
    let result = unsafe {
        WinVerifyTrustEx(
            HWND::default(),
            std::ptr::addr_of_mut!(action),
            std::ptr::addr_of_mut!(data),
        )
    };
    let state = data.hWVTStateData;
    if !state.is_null() {
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: state handle came from the verify call above.
        let _ = unsafe {
            WinVerifyTrustEx(
                HWND::default(),
                std::ptr::addr_of_mut!(action),
                std::ptr::addr_of_mut!(data),
            )
        };
    }
    result == 0
}

fn signer_organization_is(path: &Path, organization: &str) -> bool {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut store: HCERTSTORE = std::ptr::null_mut();
    let mut msg: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: wide is NUL-terminated and outlives the call; on success store
    // and msg are owned handles released below, on failure they stay null.
    let ok = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::addr_of_mut!(store),
            std::ptr::addr_of_mut!(msg),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return false;
    }
    let result = signer_organization_in(msg, store, organization);
    // SAFETY: handles came from CryptQueryObject above and are closed once.
    if !store.is_null() {
        unsafe { CertCloseStore(store, 0) };
    }
    if !msg.is_null() {
        unsafe { CryptMsgClose(msg) };
    }
    result
}

fn signer_organization_in(
    msg: *mut std::ffi::c_void,
    store: HCERTSTORE,
    organization: &str,
) -> bool {
    const FIND_ISSUER_BY_SERIAL_NUMBER: u32 = 4;
    if msg.is_null() || store.is_null() {
        return false;
    }
    let mut size: u32 = 0;
    // SAFETY: msg is a valid CryptQueryObject message handle; two-step sizing.
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            std::ptr::null_mut(),
            std::ptr::addr_of_mut!(size),
        )
    } == 0
        || size == 0
    {
        return false;
    }
    // u64 words keep the buffer 8-byte aligned for CMSG_SIGNER_INFO.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            buffer.as_mut_ptr().cast(),
            std::ptr::addr_of_mut!(size),
        )
    } == 0
    {
        return false;
    }
    // SAFETY: buffer holds a CMSG_SIGNER_INFO per CryptMsgGetParam docs and is
    // 8-byte aligned by construction; its issuer/serial blobs point into
    // msg-owned data, copied out here while the caller still holds msg open.
    let (mut issuer_bytes, mut serial_bytes) = unsafe {
        let info = &*buffer.as_ptr().cast::<CMSG_SIGNER_INFO>();
        (blob_bytes(info.Issuer), blob_bytes(info.SerialNumber))
    };
    let issuer_serial = CERT_ISSUER_SERIAL_NUMBER {
        Issuer: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(issuer_bytes.len()).unwrap_or(0),
            pbData: issuer_bytes.as_mut_ptr(),
        },
        SerialNumber: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(serial_bytes.len()).unwrap_or(0),
            pbData: serial_bytes.as_mut_ptr(),
        },
    };
    // SAFETY: store is valid; issuer_serial blobs borrowed from the copies
    // above, which outlive the call; encoding flags are the X.509/PKCS#7 pair.
    let cert = unsafe {
        CertFindCertificateInStore(
            store,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            0,
            FIND_ISSUER_BY_SERIAL_NUMBER,
            std::ptr::from_ref(&issuer_serial).cast(),
            std::ptr::null(),
        )
    };
    if cert.is_null() {
        return false;
    }
    let is_organization = cert_organization_is(cert, organization);
    // SAFETY: cert came from CertFindCertificateInStore and is freed once.
    unsafe { CertFreeCertificateContext(cert) };
    is_organization
}

fn blob_bytes(blob: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if blob.pbData.is_null() || blob.cbData == 0 {
        return Vec::new();
    }
    // SAFETY: pbData/cbData describe msg-owned bytes valid for this read.
    unsafe { std::slice::from_raw_parts(blob.pbData, blob.cbData as usize) }.to_vec()
}

fn cert_organization_is(
    cert: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
    organization: &str,
) -> bool {
    // pvTypePara for CERT_NAME_ATTR_TYPE is the OID string; 2.5.4.10 is organizationName.
    let oid = c"2.5.4.10".as_ptr().cast();
    // SAFETY: cert is a valid certificate context; sizing call passes a null
    // buffer and receives the required character count (including the null).
    let needed =
        unsafe { CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, oid, std::ptr::null_mut(), 0) };
    if needed == 0 {
        return false;
    }
    let mut buffer = vec![0u16; needed as usize];
    // SAFETY: buffer is sized from the sizing call above.
    let written = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_ATTR_TYPE,
            0,
            oid,
            buffer.as_mut_ptr(),
            needed,
        )
    };
    if written == 0 {
        return false;
    }
    let chars = written as usize;
    let text = String::from_utf16_lossy(&buffer[..chars.saturating_sub(1).min(buffer.len())]);
    text.eq_ignore_ascii_case(organization)
}

fn collect_entries<T>(
    images: Option<&[&str]>,
    project: impl Fn(String, u32, u32) -> T,
) -> io::Result<Vec<T>> {
    // SAFETY: TH32CS_SNAPPROCESS ignores the process ID and returns a new handle.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful snapshot handle is owned here and must be closed once.
    let _handle = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: snapshot stays open and entry is writable with the required dwSize.
    if unsafe { Process32FirstW(snapshot, std::ptr::addr_of_mut!(entry)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut processes = Vec::new();
    loop {
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let image = String::from_utf16_lossy(&entry.szExeFile[..end]);
        let matches =
            images.is_none_or(|names| names.iter().any(|name| image.eq_ignore_ascii_case(name)));
        if matches {
            processes.push(project(
                image,
                entry.th32ProcessID,
                entry.th32ParentProcessID,
            ));
        }
        // SAFETY: same valid handle and entry as the first call.
        if unsafe { Process32NextW(snapshot, std::ptr::addr_of_mut!(entry)) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NO_MORE_FILES.cast_signed()) {
                Ok(processes)
            } else {
                Err(error)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads real signed binaries on this machine"]
    fn authenticode_probe() {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        // System32 binaries are catalog-signed and report no embedded signature.
        let pwsh = PathBuf::from(&system_root).join(r"..\Program Files\PowerShell\7\pwsh.exe");
        for (path, organization, expect) in [
            (pwsh.as_path(), "Microsoft Corporation", true),
            (
                Path::new(r"C:\Riot Games\Riot Client\RiotClientServices.exe"),
                "Riot Games, Inc.",
                true,
            ),
        ] {
            if !path.is_file() {
                eprintln!("skip missing {path:?}");
                continue;
            }
            let start = Instant::now();
            let trust = verify_trust(path);
            let is_organization = signer_organization_is(path, organization);
            eprintln!(
                "{path:?} organization={organization:?} trust={trust} org={is_organization} in {:?} (expect {expect})",
                start.elapsed()
            );
            assert_eq!(trust && is_organization, expect);
        }
        let unsigned = std::env::current_exe().expect("test exe");
        let start = Instant::now();
        let got = authenticode_signer_is(&unsigned, "Microsoft Corporation");
        eprintln!(
            "unsigned {unsigned:?} -> {got} in {:?} (expect false)",
            start.elapsed()
        );
        assert!(!got);
    }
}
