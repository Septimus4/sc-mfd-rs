//! The MFD screen's own power and backlight, using the monitor commands (DDC/CI) it supports. Only the 768x1024 MFD
//! screen is ever controlled, never the main monitor, and never a MOZA display: what those answer to isn't known, so
//! they only go black.
use crate::latest::Latest;
use crate::util::Json;
use crate::winmon;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Devices::Display::*;

pub const POWER: u8 = 0xD6;
pub const BACKLIGHT: u8 = 0x10;
/// Off is 4, the standby kind that can be woken by a command. Never 5.
pub const ON: u32 = 1;
pub const OFF: u32 = 4;
const SETTLE_S: f64 = 0.5;

/// The screen of MFD n (0-based), or None. Anything that isn't a small second screen is refused.
pub fn find_screen(setting: &Json, n: usize) -> Option<winmon::Monitor> {
    winmon::pick_monitor_nth(&winmon::list_monitors(), setting, n).filter(winmon::is_mfd_size)
}

/// Connection to the MFD screen. Opened fresh each time.
pub struct Ddc {
    mon: PHYSICAL_MONITOR,
}

impl Ddc {
    pub fn open(setting: &Json, n: usize) -> Result<Ddc, String> {
        let mon = find_screen(setting, n).ok_or("the MFD screen isn't connected")?;
        if left_alone(&mon) {
            return Err("this screen isn't sent commands".into());
        }
        unsafe {
            let mut count = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(mon.handle as _, &mut count) == 0 || count != 1 {
                return Err(format!("expected one monitor behind the MFD screen, found {count}"));
            }
            let mut pm: [PHYSICAL_MONITOR; 1] = std::mem::zeroed();
            if GetPhysicalMonitorsFromHMONITOR(mon.handle as _, 1, pm.as_mut_ptr()) == 0 {
                return Err(format!(
                    "can't open the MFD screen (error 0x{:08X})",
                    windows_sys::Win32::Foundation::GetLastError()
                ));
            }
            Ok(Ddc { mon: pm[0] })
        }
    }

    /// (current, highest) value, or None if the screen doesn't answer.
    pub fn get(&self, code: u8) -> Option<(u32, u32)> {
        let (mut cur, mut top) = (0u32, 0u32);
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(self.mon.hPhysicalMonitor, code, std::ptr::null_mut(), &mut cur, &mut top)
        } != 0;
        if ok {
            Some((cur, top))
        } else {
            None
        }
    }

    /// Only the power mode and the backlight: other VCP codes change the screen's own settings.
    pub fn set(&self, code: u8, value: u32) -> bool {
        if !matches!(code, POWER | BACKLIGHT) {
            log::error!("refused to set the screen's VCP code {code:#04x}: only power and backlight are sent");
            return false;
        }
        unsafe { SetVCPFeature(self.mon.hPhysicalMonitor, code, value) != 0 }
    }
}

impl Drop for Ddc {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitors(1, &self.mon);
        }
    }
}

#[derive(Default)]
pub struct ScreenState {
    pub on: Option<bool>,
    pub backlight: Option<u32>,
    pub backlight_max: Option<u32>,
    refreshes: u64,
    sent: Option<(u32, u64)>,
}

/// Turns the MFD screen on and off and sets its backlight, on a worker thread.
pub struct Screen {
    pub st: Arc<Mutex<ScreenState>>,
    worker: Latest<(bool, Option<u32>)>,
}

impl Screen {
    /// The screen of MFD n (0-based).
    pub fn new(setting: &Json, n: usize) -> Self {
        let st = Arc::new(Mutex::new(ScreenState::default()));
        let (st2, setting) = (st.clone(), setting.clone());
        let worker = Latest::new("MFD screen", move |want: &(bool, Option<u32>)| apply(&st2, &setting, n, *want));
        Screen { st, worker }
    }

    pub fn set(&self, on: bool, backlight: Option<u32>) {
        self.worker.set((on, backlight));
    }

    /// It says it's on, and nothing is still being sent.
    pub fn lit(&self) -> bool {
        self.st.lock().unwrap().on == Some(true) && self.worker.is_settled()
    }

    pub fn refresh(&self) {
        self.st.lock().unwrap().refreshes += 1;
        self.worker.refresh();
    }

    pub fn close(&self, on: Option<bool>, backlight: Option<u32>, timeout: f64) -> bool {
        match on {
            None => self.worker.close(None, timeout),
            Some(o) => self.worker.close(Some((o, backlight)), timeout),
        }
    }
}

/// A screen that's sent no commands at all (a square one: a MOZA display).
fn left_alone(mon: &winmon::Monitor) -> bool {
    mon.w == mon.h
}

fn apply(st: &Arc<Mutex<ScreenState>>, setting: &Json, n: usize, want: (bool, Option<u32>)) -> bool {
    let (on, backlight) = want;
    if find_screen(setting, n).is_some_and(|m| left_alone(&m)) {
        st.lock().unwrap().on = Some(on);
        return true;
    }
    let target = if on { ON } else { OFF };
    let wanted = (target, st.lock().unwrap().refreshes);
    let Ok(screen) = Ddc::open(setting, n) else { return false };
    if st.lock().unwrap().sent != Some(wanted) {
        let Some(said) = screen.get(POWER) else { return false };
        st.lock().unwrap().sent = None;
        if !screen.set(POWER, target) {
            return false;
        }
        crate::util::sleep(SETTLE_S);
        match screen.get(POWER) {
            Some((now, _)) if now == target => {}
            _ => return false,
        }
        let mut s = st.lock().unwrap();
        s.sent = Some(wanted);
        if s.on != Some(on) {
            log::info!(
                "MFD screen turned {}{}",
                if on { "on" } else { "off" },
                if said.0 == target { " (it already said it was)" } else { "" }
            );
        }
    }
    st.lock().unwrap().on = Some(on);
    if !on {
        return true;
    }
    let mut level = screen.get(BACKLIGHT);
    if let (Some((cur, top)), Some(b)) = (level, backlight) {
        if b != cur {
            if !screen.set(BACKLIGHT, b.min(top)) {
                return false;
            }
            crate::util::sleep(SETTLE_S);
            level = screen.get(BACKLIGHT);
        }
    }
    if let Some((cur, top)) = level {
        let mut s = st.lock().unwrap();
        s.backlight = Some(cur);
        s.backlight_max = Some(top);
    }
    true
}
