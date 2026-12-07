//! Windows process enumeration. A partial snapshot is an error, never a clean process list.

use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::PathBuf,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Memory::{GetProcessHeap, HeapCompact},
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            QueryFullProcessImageNameW, TerminateProcess,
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

/// Same snapshot, plus each process's executable path when it can be queried
/// (empty when access is denied). Callers that terminate processes must verify
/// the path; a name alone is spoofable by any renamed binary.
///
/// Querying a path costs an OpenProcess + QueryFullProcessImageNameW per
/// process, so only processes whose image matches `images` (case-insensitive)
/// pay it; every other entry carries an empty path. Polling callers that only
/// ever validate a handful of known images stay in the low milliseconds
/// instead of paying hundreds of cross-process queries per snapshot.
pub fn process_snapshot_with_paths_matching(
    images: &[&str],
) -> io::Result<Vec<(String, u32, PathBuf)>> {
    Ok(snapshot_entries()?
        .into_iter()
        .map(|(image, pid, _)| {
            let path = if images.iter().any(|name| image.eq_ignore_ascii_case(name)) {
                executable_path(pid)
            } else {
                PathBuf::new()
            };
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
    let entries = snapshot_entries()?;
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

fn snapshot_entries() -> io::Result<Vec<(String, u32, u32)>> {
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
        processes.push((
            String::from_utf16_lossy(&entry.szExeFile[..end]),
            entry.th32ProcessID,
            entry.th32ParentProcessID,
        ));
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
