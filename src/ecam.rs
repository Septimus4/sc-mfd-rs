//! The WinWing (WINCTRL) 32 ECAM control panel: 22 keys (four of them blank), eleven system keys and the two CLR and
//! STS keys with a lamp each, a panel backlight and a red EMER CANC. Keys and lamps checked on the panel, 2026-12-08.
//!
//! Its keys are an ordinary game controller (report 1, one bit per key). Its lamps take the same SET_LEDX command as
//! the MFD's, the MCDU's and the UFC's, sent to the ECAM's part, 0xBB70: lamp 0 is the backlight, 1 the level of
//! every key lamp, 3 EMER CANC's level, 4 to 17 the key lamps, on or off. The protocol and the key order come from
//! rswilem/winctrl-xplane-plugin (GPL-3.0), which drives this panel in X-Plane.
//!
//! Only SET_LEDX (0x49) ever leaves here, and the panel forgets it when it's switched off.
use crate::games;
use crate::hid;
use crate::signals::Signals;
use crate::ufc_pages::Binding;
use crate::util::Json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

pub const VID: u16 = 0x4098;
pub const PID: u16 = 0xBB70;
const PART: u32 = 0xBB70;
const BACKLIGHT: u8 = 0;
const LAMP_LEVEL: u8 = 1;
const EMER_LEVEL: u8 = 3;
const FIRST_LAMP: u8 = 4;
const LAST_LAMP: u8 = 17;
const LOOK_AGAIN_S: f64 = 3.0;

/// The keys: Windows' button number (bit n of report 1 is button n + 1), the id config.json uses, what's printed on
/// it, and its lamp. Buttons 1, 3, 18 and 21 are keys with a blank cap.
pub const KEYS: [(u16, &str, &str, Option<u8>); 22] = [
    (1, "BLANK_1", "blank key, left of T.O CONFIG", None),
    (2, "TO_CONFIG", "T.O CONFIG", None),
    (3, "BLANK_2", "blank key, right of T.O CONFIG", None),
    (4, "EMER_CANC", "EMER CANC", None),
    (5, "ENG", "ENG", Some(4)),
    (6, "BLEED", "BLEED", Some(5)),
    (7, "PRESS", "PRESS", Some(6)),
    (8, "ELEC", "ELEC", Some(7)),
    (9, "HYD", "HYD", Some(8)),
    (10, "FUEL", "FUEL", Some(9)),
    (11, "APU", "APU", Some(10)),
    (12, "COND", "COND", Some(11)),
    (13, "DOOR", "DOOR", Some(12)),
    (14, "WHEEL", "WHEEL", Some(13)),
    (15, "F_CTL", "F/CTL", Some(14)),
    (16, "ALL", "ALL", None),
    (17, "CLR_L", "CLR (left)", Some(15)),
    (18, "BLANK_3", "blank key, between CLR and STS", None),
    (19, "STS", "STS", Some(16)),
    (20, "RCL", "RCL", None),
    (21, "BLANK_4", "blank key, between RCL and CLR", None),
    (22, "CLR_R", "CLR (right)", Some(17)),
];

/// The keys that have a lamp, in KEYS' order: what the pack's ECAM lamp defaults are listed for.
pub fn lamp_keys() -> impl Iterator<Item = (u16, &'static str, &'static str, u8)> {
    KEYS.iter().filter_map(|&(n, id, label, lamp)| Some((n, id, label, lamp?)))
}

pub fn key_title(n: u16) -> String {
    match KEYS.iter().find(|k| k.0 == n) {
        Some(k) => format!("{} ({n})", k.2),
        None => format!("button {n}"),
    }
}

// ------------------------------------------------------------------------------------------------- the wire

/// A SET_LEDX report for the ECAM: report 0x02, its part, the length, then 0x49, the lamp and its level.
fn lamp_report(lamp: u8, level: u8, len: usize) -> Vec<u8> {
    let mut r = vec![0u8; len.max(14)];
    r[0] = 0x02;
    r[1..5].copy_from_slice(&PART.to_le_bytes());
    r[5] = 3;
    r[6] = 0x49;
    r[7] = lamp;
    r[8] = level;
    r
}

struct Port {
    h: HANDLE,
    len: usize,
}

impl Port {
    fn open(path: &str) -> Option<Port> {
        let h = hid::open(path, GENERIC_WRITE)?;
        let len = unsafe {
            let mut pre: PHIDP_PREPARSED_DATA = 0;
            if HidD_GetPreparsedData(h, &mut pre) == 0 {
                0
            } else {
                let mut caps: HIDP_CAPS = std::mem::zeroed();
                HidP_GetCaps(pre, &mut caps);
                HidD_FreePreparsedData(pre);
                caps.OutputReportByteLength as usize
            }
        };
        if len < 14 {
            log::warn!(
                "ECAM: its output report is {len} bytes, too short for a lamp command, so nothing is sent to it"
            );
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(Port { h, len })
    }

    /// A lamp command, nothing else (checked again by hid::is_lamp_report).
    fn lamp(&self, lamp: u8, level: u8) -> bool {
        let r = lamp_report(lamp, level, self.len);
        if !hid::is_lamp_report(&r) {
            log::error!("ECAM: refused to send a report that isn't a lamp command");
            return false;
        }
        let mut written = 0u32;
        unsafe {
            WriteFile(self.h, r.as_ptr(), r.len() as u32, &mut written, std::ptr::null_mut()) != 0
                && written as usize == r.len()
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}

// ------------------------------------------------------------------------------------------------- the worker

/// What the ECAM's lights should be.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lamps {
    /// the panel's backlight and EMER CANC, 0 to 255
    pub backlight: u8,
    /// how bright a lit key lamp is, 0 to 255
    pub level: u8,
    /// the key lamps that are on (4 to 17)
    pub lit: Vec<u8>,
}

/// Send what differs from `had` (everything when there's no `had`). False if a write failed.
fn send_lamps(port: &Port, want: &Lamps, had: Option<&Lamps>) -> bool {
    let mut ok = true;
    if had.map(|h| h.backlight) != Some(want.backlight) {
        ok &= port.lamp(BACKLIGHT, want.backlight) && port.lamp(EMER_LEVEL, want.backlight);
    }
    if had.map(|h| h.level) != Some(want.level) {
        ok &= port.lamp(LAMP_LEVEL, want.level);
    }
    for lamp in FIRST_LAMP..=LAST_LAMP {
        let on = want.lit.contains(&lamp);
        if ok && had.map(|h| h.lit.contains(&lamp)) != Some(on) {
            ok &= port.lamp(lamp, on as u8);
        }
    }
    ok
}

struct St {
    want: Lamps,
    stop: bool,
    gone: bool,
    connected: Option<String>,
}

pub enum Event {
    /// button number (1-based, as Windows numbers them), down or up
    Key(u16, bool),
    Attached,
    Detached,
}

pub struct Ecam {
    st: Arc<(Mutex<St>, Condvar)>,
    rx: Receiver<Event>,
    reading: Arc<AtomicIsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Ecam {
    pub fn new(lamps: Lamps) -> Ecam {
        let st = Arc::new((Mutex::new(St { want: lamps, stop: false, gone: false, connected: None }), Condvar::new()));
        let (tx, rx) = channel();
        let reading = Arc::new(AtomicIsize::new(0));
        let (st2, reading2) = (st.clone(), reading.clone());
        let thread = std::thread::Builder::new().name("ecam".into()).spawn(move || work(st2, tx, reading2)).ok();
        Ecam { st, rx, reading, thread }
    }

    pub fn set_lamps(&self, lamps: &Lamps) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.want != *lamps {
            s.want = lamps.clone();
            c.notify_all();
        }
    }

    pub fn connected(&self) -> Option<String> {
        self.st.0.lock().unwrap().connected.clone()
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Put the key lamps out (they'd go on showing the last cautions), then stop. The backlight stays as it is.
    pub fn close(&mut self, timeout: f64) {
        {
            let (m, c) = &*self.st;
            m.lock().unwrap().stop = true;
            c.notify_all();
        }
        let h = self.reading.swap(0, Ordering::SeqCst);
        if h != 0 {
            hid::cancel(h as HANDLE);
        }
        if let Some(t) = self.thread.take() {
            let until = std::time::Instant::now() + Duration::from_secs_f64(timeout);
            while !t.is_finished() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn find() -> Option<String> {
    let tag = format!("vid_{VID:04x}&pid_{PID:04x}");
    hid::device_paths().into_iter().find(|p| p.to_lowercase().contains(&tag))
}

fn work(st: Arc<(Mutex<St>, Condvar)>, tx: Sender<Event>, reading: Arc<AtomicIsize>) {
    let (m, c) = &*st;
    let mut looked = f64::NEG_INFINITY;
    loop {
        if m.lock().unwrap().stop {
            return;
        }
        let found = if hid::worth_looking(looked) {
            looked = crate::util::mono();
            find()
        } else {
            None
        };
        let Some(path) = found else {
            let s = m.lock().unwrap();
            let _ = c.wait_timeout_while(s, Duration::from_secs_f64(LOOK_AGAIN_S), |s| !s.stop);
            continue;
        };
        let Some(port) = Port::open(&path) else {
            let s = m.lock().unwrap();
            let _ = c.wait_timeout_while(s, Duration::from_secs_f64(LOOK_AGAIN_S * 10.0), |s| !s.stop);
            continue;
        };
        m.lock().unwrap().gone = false;
        if let Some(mut rd) = hid::Reader::open(&path) {
            let raw = rd.handle as isize;
            reading.store(raw, Ordering::SeqCst);
            let (tx2, st2, reading2) = (tx.clone(), st.clone(), reading.clone());
            std::thread::Builder::new()
                .name("ecam-keys".into())
                .spawn(move || {
                    let mut down: Option<Vec<u16>> = None;
                    while let Some((now, _)) = rd.read() {
                        if let Some(down) = &mut down {
                            for k in now.iter().filter(|k| !down.contains(k)) {
                                let _ = tx2.send(Event::Key(*k, true));
                            }
                            for k in down.iter().filter(|k| !now.contains(k)) {
                                let _ = tx2.send(Event::Key(*k, false));
                            }
                            *down = now;
                        } else {
                            down = Some(now);
                        }
                    }
                    let _ = reading2.compare_exchange(raw, 0, Ordering::SeqCst, Ordering::SeqCst);
                    drop(rd);
                    let (m, c) = &*st2;
                    m.lock().unwrap().gone = true;
                    c.notify_all();
                })
                .ok();
        }
        log::info!("ECAM found ({path})");
        m.lock().unwrap().connected = Some("ECAM".into());
        let _ = tx.send(Event::Attached);
        let mut lit: Option<Lamps> = None;
        loop {
            let (want, stop, gone) = {
                let s = m.lock().unwrap();
                let s = c.wait_while(s, |s| !s.stop && !s.gone && Some(&s.want) != lit.as_ref()).unwrap();
                (s.want.clone(), s.stop, s.gone)
            };
            if stop {
                let dark = Lamps { lit: Vec::new(), ..want };
                let _ = send_lamps(&port, &dark, lit.as_ref());
                log::info!("ECAM: key lamps out");
                return;
            }
            if gone {
                break;
            }
            if !send_lamps(&port, &want, lit.as_ref()) {
                break;
            }
            lit = Some(want);
        }
        log::info!("ECAM disconnected");
        m.lock().unwrap().connected = None;
        let _ = tx.send(Event::Detached);
        let h = reading.swap(0, Ordering::SeqCst);
        if h != 0 {
            hid::cancel(h as HANDLE);
        }
    }
}

// ------------------------------------------------------------------------------------------------- what it does

fn pct(cfg: &Json, key: &str, default: f64) -> u8 {
    (cfg[key].as_f64().unwrap_or(default).clamp(0.0, 100.0) * 2.55).round() as u8
}

/// The ECAM's settings, from config.json's "ecam".
pub struct EcamUi {
    pub backlight: u8,
    pub level: u8,
    /// each lamp key's id, its lamp, and when it's lit
    pub lamps: Vec<(&'static str, u8, Binding)>,
    /// button number -> combo
    pub binds: BTreeMap<u16, String>,
    pub last_key: Option<u16>,
}

impl EcamUi {
    pub fn new(cfg: &Json) -> EcamUi {
        let p = games::star_citizen();
        let lamps = lamp_keys()
            .enumerate()
            .map(|(i, (_, id, _, lamp))| {
                (id, lamp, Binding::from_cfg(&cfg["lamps"][id], &p.lamps, &p.lamps.default_at(i), 0))
            })
            .collect();
        let mut binds = BTreeMap::new();
        for (k, v) in cfg["keys"].as_object().into_iter().flatten() {
            match (k.trim().parse::<u16>(), v.as_str()) {
                (Ok(n), Some(combo)) if KEYS.iter().any(|key| key.0 == n) && !combo.trim().is_empty() => {
                    binds.insert(n, combo.trim().to_string());
                }
                (Err(_), _) => log::warn!("ECAM: config.json \"keys\" are button numbers, not {k:?}"),
                _ => {}
            }
        }
        EcamUi {
            backlight: pct(cfg, "backlight", 60.0),
            level: pct(cfg, "lamp_level", 80.0),
            lamps,
            binds,
            last_key: None,
        }
    }

    /// A key went down: its keybind, if it has one and the game is in front.
    pub fn on_key(&mut self, n: u16, down: bool, game_in_front: bool) -> Option<String> {
        if !down {
            return None;
        }
        self.last_key = Some(n);
        log::debug!("ECAM {}", key_title(n));
        self.binds.get(&n).filter(|_| game_in_front).cloned()
    }

    pub fn lamps_from(&self, s: &Signals) -> Lamps {
        Lamps {
            backlight: self.backlight,
            level: self.level,
            lit: self.lamps.iter().filter(|(_, _, b)| b.lit(s)).map(|(_, lamp, _)| *lamp).collect(),
        }
    }

    pub fn binding(&self, id: &str) -> Option<&Binding> {
        self.lamps.iter().find(|l| l.0 == id).map(|l| &l.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lamp_commands_are_built() {
        let r = lamp_report(9, 1, 14);
        assert_eq!(r, vec![0x02, 0x70, 0xbb, 0, 0, 3, 0x49, 9, 1, 0, 0, 0, 0, 0]);
        assert!(hid::is_lamp_report(&r));
    }

    #[test]
    fn every_lamp_key_has_a_default() {
        let p = games::star_citizen();
        assert_eq!(lamp_keys().count(), 14);
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        for (i, (_, id, _, _)) in lamp_keys().enumerate() {
            let d = p.lamps.default_at(i);
            assert!(p.lamps.choice(&d).is_some(), "{id}: its default {d:?} isn't a choice");
        }
    }

    #[test]
    fn cautions_light_their_lamps() {
        let ui = EcamUi::new(&serde_json::json!({}));
        let mut s = Signals::default();
        s.text("caution.THR", Some("MINOR_ON"));
        s.text("caution.PWR", Some("NOMINAL"));
        s.num("warnings", Some(0.0));
        s.num("cautions", Some(1.0));
        let lit = ui.lamps_from(&s).lit;
        let eng = lamp_keys().find(|k| k.1 == "ENG").unwrap().3;
        let elec = lamp_keys().find(|k| k.1 == "ELEC").unwrap().3;
        assert!(lit.contains(&eng), "THR's caution lights ENG: {lit:?}");
        assert!(!lit.contains(&elec), "a nominal PWR leaves ELEC out: {lit:?}");
    }

    /// On the real ECAM, with the app closed and someone watching: the backlight, then ENG's lamp alone, then every key
    /// lamp, then all out. Only lamp commands are sent, and the panel forgets them when it's switched off. Run with:
    /// cargo test --release ecam_lamp_check -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ecam_lamp_check() {
        let wait = |s: u64| std::thread::sleep(Duration::from_secs(s));
        let path = find().expect("no ECAM connected");
        let port = Port::open(&path).expect("the ECAM can't be opened");
        let step = |what: &str| {
            let (h, m, sec) = crate::util::local_hms(crate::util::now());
            println!("{h:02}:{m:02}:{sec:02}  {what}");
        };
        println!("ECAM found. Starting in 5 s.");
        wait(5);
        step("1/4: backlight and EMER CANC at half (6 s)");
        assert!(port.lamp(BACKLIGHT, 128) && port.lamp(EMER_LEVEL, 128), "a write failed");
        wait(6);
        step("2/4: ENG's lamp alone (6 s)");
        assert!(port.lamp(LAMP_LEVEL, 255) && port.lamp(4, 1), "a write failed");
        wait(6);
        assert!(port.lamp(4, 0), "a write failed");
        step("3/4: every key lamp (6 s)");
        for lamp in FIRST_LAMP..=LAST_LAMP {
            assert!(port.lamp(lamp, 1), "a write failed");
        }
        wait(6);
        step("4/4: key lamps out; the backlight stays at half");
        for lamp in FIRST_LAMP..=LAST_LAMP {
            assert!(port.lamp(lamp, 0), "a write failed");
        }
    }

    /// On the real ECAM, read only: press each key when it's named, to check KEYS. Run with:
    /// cargo test --release ecam_key_capture -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ecam_key_capture() {
        use std::io::Write;
        let path = find().expect("no ECAM connected");
        let mut rd = hid::Reader::open(&path).expect("the ECAM can't be read");
        let (tx, rx) = channel::<Vec<u16>>();
        std::thread::spawn(move || {
            while let Some((now, _)) = rd.read() {
                if tx.send(now).is_err() {
                    return;
                }
            }
        });
        println!("ECAM found. Press each key when it's named; nothing for 10 s skips it.\n");
        let mut out = Vec::new();
        let mut held: Vec<u16> = Vec::new();
        for (n, _, label, _) in KEYS {
            print!("{label} ... ");
            let _ = std::io::stdout().flush();
            while let Ok(now) = rx.try_recv() {
                held = now;
            }
            let mut got = Vec::new();
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while let Ok(now) = rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                for k in now.iter().filter(|k| !held.contains(k)) {
                    if !got.contains(k) {
                        got.push(*k);
                    }
                }
                held = now;
                if !got.is_empty() && held.is_empty() {
                    break;
                }
            }
            let verdict = match got.as_slice() {
                [] => "skipped".to_string(),
                [k] if *k == n => format!("button {k}, as listed"),
                other => format!("buttons {other:?}, NOT button {n} as listed"),
            };
            println!("{verdict}");
            out.push(serde_json::json!({"key": label, "listed": n, "got": got}));
        }
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("ecam-keys.json");
        std::fs::write(&file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        println!("\nSaved to {}", file.display());
    }
}
