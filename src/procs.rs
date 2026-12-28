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

/// Is Star Citizen running, and since when (epoch seconds)? One look at Windows' list for both.
pub fn sc_now() -> (Option<bool>, Option<f64>) {
    let ids = sc_ids();
    (ids.as_ref().map(|v| !v.is_empty()), started_at(ids.unwrap_or_default()))
}

fn started_at(ids: Vec<u32>) -> Option<f64> {
    let mut found: Vec<f64> = Vec::new();
    for pid in ids {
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

/// Full path of a running StarCitizen.exe, or None. Since 5.0 Windows may not give the game's own path (its anti-cheat
/// hides it), so the game's launcher, which sits one folder up, says where it is.
pub fn running_sc_exe() -> Option<String> {
    let game = sc_ids().unwrap_or_default();
    if game.is_empty() {
        return None;
    }
    game.into_iter().find_map(exe_of_pid).or_else(|| {
        let launcher = ids_named("starcitizen_launcher.exe")?.into_iter().find_map(exe_of_pid)?;
        let exe = std::path::Path::new(&launcher).parent()?.join("Bin64").join("StarCitizen.exe");
        exe.exists().then(|| exe.to_string_lossy().into_owned())
    })
}
