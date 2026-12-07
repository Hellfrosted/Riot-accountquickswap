//! Windows process enumeration. A partial snapshot is an error, never a clean process list.

use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    Security::{
        Cryptography::{
            CERT_ISSUER_SERIAL_NUMBER, CERT_NAME_SIMPLE_DISPLAY_TYPE,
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
pub fn process_snapshot() -> io::Result<Vec<(String, u32)>> {
    Ok(snapshot_entries()?
        .into_iter()
        .map(|(image, pid, _)| (image, pid))
        .collect())
}

/// Same snapshot, keeping only processes whose image matches `images`
/// (case-insensitive). Polling callers that only ever look for a handful of
/// known images skip allocating a String per unrelated process.
pub fn process_snapshot_matching(images: &[&str]) -> io::Result<Vec<(String, u32)>> {
    Ok(collect_entries(Some(images), true)?
        .into_iter()
        .map(|(image, pid, _)| (image, pid))
        .collect())
}

/// Same snapshot, keeping only processes whose image matches `images`
/// (case-insensitive), each with its executable path when it can be queried
/// (empty when access is denied). Callers that terminate processes must verify
/// the path; a name alone is spoofable by any renamed binary.
///
/// Filtering at enumeration time keeps polling callers (shutdown confirmation
/// every few milliseconds) out of hundreds of OpenProcess path queries and
/// per-process allocations per snapshot.
pub fn process_snapshot_with_paths_matching(
    images: &[&str],
) -> io::Result<Vec<(String, u32, PathBuf)>> {
    Ok(collect_entries(Some(images), true)?
        .into_iter()
        .map(|(image, pid, _)| {
            let path = executable_path(pid);
            (image, pid, path)
        })
        .collect())
}

/// Releases free blocks at the top of the process heap back to the OS.
/// Rust allocations are fixed (non-movable), so this only coalesces free
/// space and decomits whole free segments; it cannot move a live block.
/// Startup churn (view builds, JSON, decode scratch) otherwise leaves those
/// pages committed for the life of the process.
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
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: handle is valid, buffer/len point at writable storage.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) };
    // SAFETY: handle came from OpenProcess above and is closed exactly once.
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return PathBuf::new();
    }
    PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Terminates each root PID and every descendant it has in a fresh snapshot,
/// children before parents. A root that already exited is success, not an
/// error. This replaces spawning `taskkill /F /T` per PID (a process creation
/// plus interpreter startup per target) with direct handle operations;
/// callers that need a fallback for access-denied targets (e.g. an elevated
/// client) keep their own.
pub fn terminate_trees(roots: &[u32]) -> io::Result<()> {
    // Only pid/parent links are needed here; skip per-process image strings.
    let entries = collect_entries(None, false)?;
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (_, pid, parent) in &entries {
        children.entry(*parent).or_default().push(*pid);
    }
    let mut order = Vec::new();
    let mut stack: Vec<u32> = roots.to_vec();
    while let Some(pid) = stack.pop() {
        if pid == 0 {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
        order.push(pid);
    }
    let mut failure = None;
    for pid in order {
        if let Err(error) = terminate_pid(pid)
            && failure.is_none()
        {
            failure = Some(error);
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn terminate_pid(pid: u32) -> io::Result<()> {
    // SAFETY: PROCESS_TERMINATE is the minimal right for TerminateProcess; the
    // handle is closed exactly once. A PID that exited between the snapshot
    // and here fails OpenProcess with ERROR_INVALID_PARAMETER: that is the
    // desired end state, so it counts as success.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(())
        } else {
            Err(error)
        };
    }
    // SAFETY: handle is valid and owned; TerminateProcess does not consume it.
    let terminated = unsafe { TerminateProcess(handle, 1) };
    let result = if terminated == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    // SAFETY: handle is closed exactly once.
    unsafe { CloseHandle(handle) };
    result
}

/// Waits until every PID has exited or `timeout` elapses; true when all are
/// gone. A PID that already exited (or never existed) counts as gone. This
/// replaces polling full process snapshots while a killed process tears
/// down: each Toolhelp snapshot costs several milliseconds regardless of
/// filtering, while the kernel signals handle waits for free. When a handle
/// cannot be opened for a reason other than "already gone" this returns
/// false and callers fall back to snapshot polling.
pub fn wait_processes_exited(pids: &[u32], timeout: std::time::Duration) -> bool {
    let mut handles = Vec::new();
    for pid in pids {
        if *pid == 0 {
            continue;
        }
        // SAFETY: SYNCHRONIZE is the minimal right for waiting; handles are
        // closed exactly once below.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, *pid) };
        if handle.is_null() {
            if io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                continue;
            }
            for handle in handles {
                unsafe { CloseHandle(handle) };
            }
            return false;
        }
        handles.push(handle);
    }
    if handles.is_empty() {
        return true;
    }
    let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    let mut all_exited = true;
    // WaitForMultipleObjects accepts at most 64 handles per call.
    for chunk in handles.chunks(64) {
        // SAFETY: chunk is a valid array of open handles for this call.
        let rc =
            unsafe { WaitForMultipleObjects(chunk.len() as u32, chunk.as_ptr(), 1, timeout_ms) };
        if rc != 0 {
            // WAIT_OBJECT_0; timeout or failure both fall back to polling.
            all_exited = false;
            break;
        }
    }
    for handle in handles {
        // SAFETY: each handle was opened above and is closed exactly once.
        unsafe { CloseHandle(handle) };
    }
    all_exited
}

/// True when `path` carries a valid embedded Authenticode signature (chain
/// trusted, revocation checked) whose signer certificate's display name
/// contains `needle`. Replaces shelling out to PowerShell's
/// `Get-AuthenticodeSignature` (~0.5s process spawn per launch) with direct
/// WinVerifyTrust + signer-certificate lookup (tens of ms). Any failure at
/// any step is false: callers must refuse to run the file.
pub fn authenticode_signer_contains(path: &Path, needle: &str) -> bool {
    verify_trust(path) && signer_name_contains(path, needle)
}

// WinTrust.h WTD_USE_IE4_TRUST_FLAG. (The windows-sys 0.101 constant of this
// name holds a different value; the SDK literal is what WinVerifyTrust reads.)
const WTD_USE_IE4_TRUST_FLAG_SDK: u32 = 0x100;

fn verify_trust(path: &Path) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: INVALID_HANDLE_VALUE,
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_USE_IE4_TRUST_FLAG_SDK,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: data/file_info are fully initialized and outlive the call; the
    // wide path is NUL-terminated; WTD_UI_NONE needs no window handle.
    let result = unsafe { WinVerifyTrustEx(HWND::default(), &mut action, &mut data) };
    let state = data.hWVTStateData;
    if !state.is_null() {
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: state handle came from the verify call above.
        let _ = unsafe { WinVerifyTrustEx(HWND::default(), &mut action, &mut data) };
    }
    result == 0
}

fn signer_name_contains(path: &Path, needle: &str) -> bool {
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
            &mut store,
            &mut msg,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return false;
    }
    let result = signer_name_in(msg, store, needle);
    // SAFETY: handles came from CryptQueryObject above and are closed once.
    if !store.is_null() {
        unsafe { CertCloseStore(store, 0) };
    }
    if !msg.is_null() {
        unsafe { CryptMsgClose(msg) };
    }
    result
}

fn signer_name_in(msg: *mut std::ffi::c_void, store: HCERTSTORE, needle: &str) -> bool {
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
            &mut size,
        )
    } == 0
        || size == 0
    {
        return false;
    }
    let mut buffer = vec![0u8; size as usize];
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    } == 0
    {
        return false;
    }
    // SAFETY: buffer holds a CMSG_SIGNER_INFO per CryptMsgGetParam docs; its
    // issuer/serial blobs point into msg-owned data, copied out here while
    // the caller still holds msg open.
    let (issuer_bytes, serial_bytes) = unsafe {
        let info = &*buffer.as_ptr().cast::<CMSG_SIGNER_INFO>();
        (blob_bytes(info.Issuer), blob_bytes(info.SerialNumber))
    };
    let issuer_serial = CERT_ISSUER_SERIAL_NUMBER {
        Issuer: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
            cbData: issuer_bytes.len() as u32,
            pbData: issuer_bytes.as_ptr() as *mut u8,
        },
        SerialNumber: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
            cbData: serial_bytes.len() as u32,
            pbData: serial_bytes.as_ptr() as *mut u8,
        },
    };
    // CERT_FIND_ISSUER_BY_SERIAL_NUMBER (WinCrypt.h value 4).
    const FIND_ISSUER_BY_SERIAL_NUMBER: u32 = 4;
    // SAFETY: store is valid; issuer_serial blobs borrowed from the copies
    // above, which outlive the call; encoding flags are the X.509/PKCS#7 pair.
    let cert = unsafe {
        CertFindCertificateInStore(
            store,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            0,
            FIND_ISSUER_BY_SERIAL_NUMBER,
            &raw const issuer_serial as *const std::ffi::c_void,
            std::ptr::null(),
        )
    };
    if cert.is_null() {
        return false;
    }
    let contains = cert_name_contains(cert, needle);
    // SAFETY: cert came from CertFindCertificateInStore and is freed once.
    unsafe { CertFreeCertificateContext(cert) };
    contains
}

fn blob_bytes(blob: windows_sys::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if blob.pbData.is_null() || blob.cbData == 0 {
        return Vec::new();
    }
    // SAFETY: pbData/cbData describe msg-owned bytes valid for this read.
    unsafe { std::slice::from_raw_parts(blob.pbData, blob.cbData as usize) }.to_vec()
}

fn cert_name_contains(
    cert: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
    needle: &str,
) -> bool {
    // SAFETY: cert is a valid certificate context; sizing call passes a null
    // buffer and receives the required character count (including the null).
    let needed = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        )
    };
    if needed == 0 {
        return false;
    }
    let mut buffer = vec![0u16; needed as usize];
    // SAFETY: buffer is sized from the sizing call above.
    let written = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            buffer.as_mut_ptr(),
            needed,
        )
    };
    if written == 0 {
        return false;
    }
    let chars = written as usize;
    let text = String::from_utf16_lossy(&buffer[..chars.saturating_sub(1).min(buffer.len())]);
    text.contains(needle)
}

fn snapshot_entries() -> io::Result<Vec<(String, u32, u32)>> {
    collect_entries(None, true)
}

fn collect_entries(
    images: Option<&[&str]>,
    keep_image: bool,
) -> io::Result<Vec<(String, u32, u32)>> {
    // SAFETY: TH32CS_SNAPPROCESS ignores the process ID and returns a new handle.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful snapshot handle is owned here and must be closed once.
    let _handle = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: snapshot stays open and entry is writable with the required dwSize.
    if unsafe { Process32FirstW(snapshot, &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut processes = Vec::new();
    loop {
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let image = if keep_image {
            String::from_utf16_lossy(&entry.szExeFile[..end])
        } else {
            String::new()
        };
        let matches =
            images.is_none_or(|names| names.iter().any(|name| image.eq_ignore_ascii_case(name)));
        if matches {
            processes.push((image, entry.th32ProcessID, entry.th32ParentProcessID));
        }
        // SAFETY: same valid handle and entry as the first call.
        if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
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
    use std::time::Instant;

    #[test]
    #[ignore = "reads real signed binaries on this machine"]
    fn authenticode_probe() {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        // Embedded-signature subject (System32 binaries are catalog-signed and
        // correctly report no embedded signature to WinVerifyTrust).
        let pwsh = PathBuf::from(&system_root).join(r"..\Program Files\PowerShell\7\pwsh.exe");
        for (path, needle, expect) in [
            (pwsh.as_path(), "Microsoft", true),
            (
                Path::new(r"C:\Riot Games\Riot Client\RiotClientServices.exe"),
                "Riot Games",
                true,
            ),
        ] {
            if !path.is_file() {
                eprintln!("skip missing {path:?}");
                continue;
            }
            let start = Instant::now();
            let trust = verify_trust(path);
            let name = signer_name_contains(path, needle);
            eprintln!(
                "{path:?} needle={needle:?} trust={trust} name={name} in {:?} (expect {expect})",
                start.elapsed()
            );
            assert_eq!(trust && name, expect);
        }
        let unsigned = std::env::current_exe().expect("test exe");
        let start = Instant::now();
        let got = authenticode_signer_contains(&unsigned, "Microsoft");
        eprintln!(
            "unsigned {unsigned:?} -> {got} in {:?} (expect false)",
            start.elapsed()
        );
        assert!(!got);
    }
}
