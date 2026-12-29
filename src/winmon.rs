//! Windows helpers: DPI awareness, monitor enumeration, window styling, one copy of the app at a time.
use crate::util;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub struct Monitor {
    pub device: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
    pub handle: isize,
}

impl std::fmt::Display for Monitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}x{} at {},{}{}",
            self.device,
            self.w,
            self.h,
            self.x,
            self.y,
            if self.primary { " (primary)" } else { "" }
        )
    }
}

/// Use physical pixels so monitor coordinates and window sizes match exactly.
pub fn set_dpi_aware() {
    unsafe {
        use windows_sys::Win32::UI::HiDpi::*;
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE);
        }
    }
}

unsafe extern "system" fn enum_cb(hmon: HMONITOR, _hdc: HDC, _r: *mut RECT, lp: LPARAM) -> BOOL {
    let mons = &mut *(lp as *mut Vec<Monitor>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut _ as *mut MONITORINFO) != 0 {
        let r = info.monitorInfo.rcMonitor;
        mons.push(Monitor {
            device: util::from_wide(&info.szDevice),
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
            primary: info.monitorInfo.dwFlags & 1 != 0,
            handle: hmon as isize,
        });
    }
    1
}

pub fn list_monitors() -> Vec<Monitor> {
    let mut mons: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(enum_cb), &mut mons as *mut _ as LPARAM);
    }
    mons
}

/// True for a screen that can be the MFD's: its exact size (a CarrierAce MFD's, or the square one of a MOZA FMP18
/// display), and never the main monitor.
pub fn is_mfd_size(m: &Monitor) -> bool {
    matches!((m.w, m.h), (768, 1024) | (1024, 768) | (800, 800)) && !m.primary
}

/// Every screen that can be an MFD's, left to right, then top to bottom: "auto" gives MFD n the nth of these.
pub fn mfd_screens(mons: &[Monitor]) -> Vec<Monitor> {
    let mut out: Vec<Monitor> = mons.iter().filter(|m| is_mfd_size(m)).cloned().collect();
    out.sort_by_key(|m| (m.x, m.y));
    out
}

/// Choose the screen of MFD n (0-based), or None if it isn't there. The setting is "auto", a device name like
/// `\\.\DISPLAY3`, or an index into the list of every monitor.
pub fn pick_monitor_nth(mons: &[Monitor], setting: &util::Json, n: usize) -> Option<Monitor> {
    if let Some(i) = setting.as_i64() {
        return if i >= 0 && (i as usize) < mons.len() { Some(mons[i as usize].clone()) } else { None };
    }
    let s = setting.as_str().filter(|s| !s.is_empty()).unwrap_or("auto");
    if !s.eq_ignore_ascii_case("auto") {
        return mons.iter().find(|m| m.device.eq_ignore_ascii_case(s)).cloned();
    }
    mfd_screens(mons).into_iter().nth(n)
}

/// Pin the borderless window onto the monitor; optionally never take focus.
pub fn style_window(hwnd: HWND, mon: &Monitor, topmost: bool, no_activate: bool) {
    unsafe {
        if no_activate {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let ex = (ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize) & !(WS_EX_APPWINDOW as isize);
            ShowWindow(hwnd, SW_HIDE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        SetWindowPos(hwnd, after, mon.x, mon.y, mon.w, mon.h, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);
    }
}

/// False if another copy is already running. The mutex is kept for as long as the app runs.
pub fn single_instance(name: &str) -> bool {
    unsafe {
        let w = util::wide(&format!("Local\\{name}"));
        let h = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, w.as_ptr());
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        if h.is_null() {
            return true;
        }
        let _ = h; // kept open for as long as the app runs
        !already
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mon(device: &str, x: i32, w: i32, h: i32, primary: bool) -> Monitor {
        Monitor { device: device.into(), x, y: 0, w, h, primary, handle: 0 }
    }

    #[test]
    fn auto_gives_each_mfd_a_screen_left_to_right() {
        let mons = vec![
            mon(r"\.\DISPLAY1", 0, 2560, 1440, true),
            mon(r"\.\DISPLAY4", 4864, 768, 1024, false),
            mon(r"\.\DISPLAY2", 2560, 768, 1024, false),
            mon(r"\.\DISPLAY3", 3328, 1024, 768, false),
            mon(r"\.\DISPLAY5", -1920, 1920, 1080, false),
        ];
        let pick = |s: serde_json::Value, n| pick_monitor_nth(&mons, &s, n).map(|m| m.device);
        assert_eq!(pick(json!("auto"), 0).as_deref(), Some(r"\.\DISPLAY2"));
        assert_eq!(pick(json!("auto"), 1).as_deref(), Some(r"\.\DISPLAY3"));
        assert_eq!(pick(json!("auto"), 2).as_deref(), Some(r"\.\DISPLAY4"));
        assert_eq!(pick(json!("auto"), 3), None);
        // a name or an index means that screen, whichever MFD asks
        assert_eq!(pick(json!(r"\.\display4"), 0).as_deref(), Some(r"\.\DISPLAY4"));
        assert_eq!(pick(json!(2), 1).as_deref(), Some(r"\.\DISPLAY2"));
        assert_eq!(pick_monitor_nth(&mons, &json!("auto"), 0).map(|m| m.device).as_deref(), Some(r"\.\DISPLAY2"));
    }
}
