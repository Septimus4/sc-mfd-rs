//! Running programs: is Star Citizen running, where is it, when did it start.
use crate::util;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;

/// (pid, exe file name) of every process, or None if Windows couldn't list them.
pub fn list() -> Option<Vec<(u32, String)>> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut out = Vec::new();
        if Process32FirstW(snap, &mut entry) == 0 {
            CloseHandle(snap);
            return None;
        }
        loop {
            out.push((entry.th32ProcessID, util::from_wide(&entry.szExeFile)));
            if Process32NextW(snap, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snap);
        Some(out)
    }
}

pub fn ids_named(name: &str) -> Option<Vec<u32>> {
    let lower = name.to_lowercase();
    list().map(|l| l.into_iter().filter(|(_, n)| n.to_lowercase() == lower).map(|(p, _)| p).collect())
}

/// Full path of a process's exe.
pub fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        if ok {
            Some(String::from_utf16_lossy(&buf[..n as usize]))
        } else {
            None
        }
    }
}

fn sc_ids() -> Option<Vec<u32>> {
    ids_named("starcitizen.exe")
}

/// Is Star Citizen running? None = couldn't check.
pub fn sc_running() -> Option<bool> {
    sc_ids().map(|v| !v.is_empty())
}

/// When Star Citizen started (epoch seconds), or None.
pub fn sc_started_at() -> Option<f64> {
    let mut found: Vec<f64> = Vec::new();
    for pid in sc_ids().unwrap_or_default() {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                continue;
            }
            let mut t: [FILETIME; 4] = std::mem::zeroed();
            if GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) != 0 {
                let ticks = ((t[0].dwHighDateTime as u64) << 32) + t[0].dwLowDateTime as u64;
                found.push(ticks as f64 / 1e7 - 11644473600.0);
            }
            CloseHandle(h);
        }
    }
    found.into_iter().reduce(f64::min)
}

/// Full path of a running StarCitizen.exe, or None.
pub fn running_sc_exe() -> Option<String> {
    sc_ids().unwrap_or_default().into_iter().find_map(exe_of_pid)
}
