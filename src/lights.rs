//! Brightness of the MFD's button lights (one green backlight shared by every button). The command is 14 bytes: 02,
//! the part ID (low byte first), 00 00 03 49, the light's number, its level (0-255), then zeros. Confirmed on a
//! real MFD.
use crate::latest::Latest;
use crate::util::Json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const VID: u16 = 0x4098;
pub const PID: u16 = 0xBEE0;
const PART: u16 = 0xBE0D;
const LIGHT: u8 = 0;

pub fn percent_to_level(percent: f64) -> u8 {
    crate::util::pyround(255.0 * percent.trunc().clamp(0.0, 100.0) / 100.0) as u8
}

pub fn report(level: u8) -> [u8; 14] {
    [0x02, (PART & 0xFF) as u8, (PART >> 8) as u8, 0, 0, 0x03, 0x49, LIGHT, level, 0, 0, 0, 0, 0]
}

pub struct Lights {
    pub supported: bool,
    /// the HID path of this station's MFD, once its buttons have been found. Until then, with one MFD the report
    /// goes to the only MFD there is; with several it waits, so it can't light another station's MFD
    path: Arc<Mutex<Option<String>>>,
    /// this station's MFD isn't a CarrierAce one, so it's sent nothing
    other: Arc<AtomicBool>,
    worker: Latest<u8>,
}

impl Lights {
    pub fn new(device: &Json, stations: usize) -> Self {
        let p = |k: &str| {
            let v = device
                .get(k)
                .map(|v| match v {
                    Json::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            u16::from_str_radix(v.trim(), 16).ok()
        };
        // any of the three CarrierAce MFDs (L, C, R): they share the part number and the light command
        let supported = matches!((p("vid"), p("pid")), (Some(v), Some(pi)) if crate::hw::role_of(v, pi).is_some());
        let path: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let to = path.clone();
        let other = Arc::new(AtomicBool::new(false));
        let skip = other.clone();
        let worker = Latest::new("button lights", move |level: &u8| {
            if skip.load(Ordering::SeqCst) {
                return true;
            }
            let report = report(*level);
            let path = to.lock().unwrap().clone();
            let ok = match &path {
                Some(p) => crate::hid::write_path(p, &report),
                None if stations <= 1 => crate::hid::write_to(VID, PID, &report),
                None => return true, // sent once this station's MFD is found (use_path)
            };
            log::debug!(
                "button lights {} -> {}: {}",
                level,
                path.as_deref().unwrap_or("the only MFD"),
                if ok { "sent" } else { "failed" }
            );
            ok
        });
        Lights { supported, path, other, worker }
    }

    /// Send the lights to this MFD (its HID path). Sends the current level again if it's a different MFD.
    pub fn use_path(&self, path: &str) {
        self.other.store(false, Ordering::SeqCst);
        let changed = {
            let mut p = self.path.lock().unwrap();
            if p.as_deref() == Some(path) {
                false
            } else {
                *p = Some(path.to_string());
                true
            }
        };
        if changed {
            self.worker.refresh();
        }
    }

    /// This station's MFD is another make's: its lights aren't known, so nothing is sent.
    pub fn leave_alone(&self) {
        self.other.store(true, Ordering::SeqCst);
    }

    pub fn set(&self, level: u8) {
        if self.supported {
            self.worker.set(level);
        }
    }

    pub fn refresh(&self) {
        self.worker.refresh();
    }

    pub fn close(&self, level: Option<u8>, timeout: f64) -> bool {
        match level {
            Some(l) if self.supported => self.worker.close(Some(l), timeout),
            _ => self.worker.close(None, timeout) && self.supported,
        }
    }
}
