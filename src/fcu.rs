//! The WinWing (WINCTRL) Airbus FCU, with an EFIS on either side or both: one USB device, whose product id says which
//! EFIS panels are plugged into it.
//!
//! - Keys: report 1, one bit each, bytes 1-4 the FCU's, 5-8 the left EFIS's, 9-12 the right EFIS's (Windows numbers
//!   them 1-32, 33-64, 65-96). The four FCU knobs turn as a DEC and an INC button, and push and pull as two more.
//! - Lamps: SET_LEDX (0x49) on report 0x02, as on the other panels, to part 0xBB10 (the FCU), 0xBF0D (left EFIS) or
//!   0xBF0E (right EFIS). Lamp 0 is the backlight, 1 the glass, 2 the green lamps' level, then the button lamps.
//! - Glass: a 64-byte report 0xF0 with the segments, then a short 0xF0 commit, each carrying a counter. The FCU's has
//!   SPD (3 digits), HDG (3), ALT (5) and V/S (4) and the words above them; each EFIS's, four digits.
//!
//! The protocol is rswilem/winctrl-xplane-plugin's (GPL-3.0), which drives this panel in X-Plane, with the HID notes
//! of schenlap's winwing_fcu. Every report is built here from fixed headers and checked by `allowed` before it's
//! written; the panel forgets all of it when it's switched off.
use crate::games;
use crate::hid;
use crate::signals::{Signals, Value};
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
/// (USB product id, what's there, left EFIS, right EFIS)
pub const MODELS: [(u16, &str, bool, bool); 4] = [
    (0xBB10, "FCU", false, false),
    (0xBC1D, "FCU + EFIS (left)", true, false),
    (0xBC1E, "FCU + EFIS (right)", false, true),
    (0xBA01, "FCU + both EFIS", true, true),
];
const LOOK_AGAIN_S: f64 = 3.0;
const LEN: usize = 64;

/// The three parts: the bytes that say which, in a lamp report (part id, little-endian) and in a glass report.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Fcu,
    EfisL,
    EfisR,
}

impl Part {
    fn id(self) -> [u8; 2] {
        match self {
            Part::Fcu => [0x10, 0xBB],
            Part::EfisL => [0x0D, 0xBF],
            Part::EfisR => [0x0E, 0xBF],
        }
    }
}

/// The button lamps: part, lamp number, the id config.json uses, what's printed on the button.
pub const LAMPS: [(Part, u8, &str, &str); 20] = [
    (Part::Fcu, 3, "LOC", "LOC"),
    (Part::Fcu, 5, "AP1", "AP1"),
    (Part::Fcu, 7, "AP2", "AP2"),
    (Part::Fcu, 9, "ATHR", "A/THR"),
    (Part::Fcu, 11, "EXPED", "EXPED"),
    (Part::Fcu, 13, "APPR", "APPR"),
    (Part::EfisL, 3, "L_FD", "FD (left EFIS)"),
    (Part::EfisL, 4, "L_LS", "LS (left EFIS)"),
    (Part::EfisL, 5, "L_CSTR", "CSTR (left EFIS)"),
    (Part::EfisL, 6, "L_WPT", "WPT (left EFIS)"),
    (Part::EfisL, 7, "L_VORD", "VOR.D (left EFIS)"),
    (Part::EfisL, 8, "L_NDB", "NDB (left EFIS)"),
    (Part::EfisL, 9, "L_ARPT", "ARPT (left EFIS)"),
    (Part::EfisR, 3, "R_FD", "FD (right EFIS)"),
    (Part::EfisR, 4, "R_LS", "LS (right EFIS)"),
    (Part::EfisR, 5, "R_CSTR", "CSTR (right EFIS)"),
    (Part::EfisR, 6, "R_WPT", "WPT (right EFIS)"),
    (Part::EfisR, 7, "R_VORD", "VOR.D (right EFIS)"),
    (Part::EfisR, 8, "R_NDB", "NDB (right EFIS)"),
    (Part::EfisR, 9, "R_ARPT", "ARPT (right EFIS)"),
];
const BACKLIGHT: u8 = 0;
const GLASS_LIGHT: u8 = 1;
const GREEN_LEVEL: u8 = 2;
const EXPED_BACKLIGHT: u8 = 30;

/// The keys, as Windows numbers them: FCU 1-27, left EFIS 33-62, right EFIS 65-94 (the right EFIS's ADF/VOR switches
/// run the other way round, as on the panel).
pub const KEYS: [(u16, &str); 87] = [
    (1, "SPD/MACH"),
    (2, "LOC"),
    (3, "HDG-V/S / TRK-FPA"),
    (4, "AP1"),
    (5, "AP2"),
    (6, "A/THR"),
    (7, "EXPED"),
    (8, "METRIC ALT"),
    (9, "APPR"),
    (10, "SPD knob, turned left"),
    (11, "SPD knob, turned right"),
    (12, "SPD knob, pushed"),
    (13, "SPD knob, pulled"),
    (14, "HDG knob, turned left"),
    (15, "HDG knob, turned right"),
    (16, "HDG knob, pushed"),
    (17, "HDG knob, pulled"),
    (18, "ALT knob, turned left"),
    (19, "ALT knob, turned right"),
    (20, "ALT knob, pushed"),
    (21, "ALT knob, pulled"),
    (22, "V/S knob, turned left"),
    (23, "V/S knob, turned right"),
    (24, "V/S knob, pushed"),
    (25, "V/S knob, pulled"),
    (26, "ALT step 100"),
    (27, "ALT step 1000"),
    (33, "FD (left)"),
    (34, "LS (left)"),
    (35, "CSTR (left)"),
    (36, "WPT (left)"),
    (37, "VOR.D (left)"),
    (38, "NDB (left)"),
    (39, "ARPT (left)"),
    (40, "baro knob pushed (left)"),
    (41, "baro knob pulled (left)"),
    (42, "baro knob turned left (left)"),
    (43, "baro knob turned right (left)"),
    (44, "inHg (left)"),
    (45, "hPa (left)"),
    (46, "mode LS (left)"),
    (47, "mode VOR (left)"),
    (48, "mode NAV (left)"),
    (49, "mode ARC (left)"),
    (50, "mode PLAN (left)"),
    (51, "range 10 (left)"),
    (52, "range 20 (left)"),
    (53, "range 40 (left)"),
    (54, "range 80 (left)"),
    (55, "range 160 (left)"),
    (56, "range 320 (left)"),
    (57, "1: ADF (left)"),
    (58, "1: OFF (left)"),
    (59, "1: VOR (left)"),
    (60, "2: ADF (left)"),
    (61, "2: OFF (left)"),
    (62, "2: VOR (left)"),
    (65, "FD (right)"),
    (66, "LS (right)"),
    (67, "CSTR (right)"),
    (68, "WPT (right)"),
    (69, "VOR.D (right)"),
    (70, "NDB (right)"),
    (71, "ARPT (right)"),
    (72, "baro knob pushed (right)"),
    (73, "baro knob pulled (right)"),
    (74, "baro knob turned left (right)"),
    (75, "baro knob turned right (right)"),
    (76, "inHg (right)"),
    (77, "hPa (right)"),
    (78, "mode LS (right)"),
    (79, "mode VOR (right)"),
    (80, "mode NAV (right)"),
    (81, "mode ARC (right)"),
    (82, "mode PLAN (right)"),
    (83, "range 10 (right)"),
    (84, "range 20 (right)"),
    (85, "range 40 (right)"),
    (86, "range 80 (right)"),
    (87, "range 160 (right)"),
    (88, "range 320 (right)"),
    (89, "1: VOR (right)"),
    (90, "1: OFF (right)"),
    (91, "1: ADF (right)"),
    (92, "2: VOR (right)"),
    (93, "2: OFF (right)"),
    (94, "2: ADF (right)"),
];

pub fn key_title(n: u16) -> String {
    match KEYS.iter().find(|k| k.0 == n) {
        Some(k) => format!("{} ({n})", k.1),
        None => format!("button {n}"),
    }
}

// ------------------------------------------------------------------------------------------------- the glass

/// A character's segments, as the FCU's SPD digits take them (bit 7 top, 6 upper right, 5 lower right, 4 bottom,
/// 3 upper left, 2 middle, 1 lower left). None for one the glass can't draw.
fn segments(c: char) -> Option<u8> {
    Some(match c.to_ascii_uppercase() {
        '0' | 'O' => 0xFA,
        '1' | 'I' => 0x60,
        '2' | 'Z' => 0xD6,
        '3' => 0xF4,
        '4' => 0x6C,
        '5' | 'S' => 0xBC,
        '6' | 'G' => 0xBE,
        '7' => 0xE0,
        '8' | 'B' => 0xFE,
        '9' => 0xFC,
        'A' => 0xEE,
        'C' => 0x9A,
        'D' => 0x76,
        'E' => 0x9E,
        'F' => 0x8E,
        'H' => 0x6E,
        'J' => 0x70,
        'L' => 0x1A,
        'N' => 0x26,
        'P' => 0xCE,
        'R' => 0x06,
        'T' => 0x1E,
        'U' => 0x7A,
        'Y' => 0x7C,
        '-' => 0x04,
        ' ' => 0x00,
        _ => return None,
    })
}

/// `text` right-aligned in `n` places, as segment bytes: the last character first.
fn encode(n: usize, text: &str) -> Vec<u8> {
    let chars: Vec<char> = text.chars().filter(|c| segments(*c).is_some()).collect();
    let tail = &chars[chars.len().saturating_sub(n)..];
    let padded: Vec<char> = std::iter::repeat_n(' ', n - tail.len()).chain(tail.iter().copied()).collect();
    padded.iter().rev().map(|c| segments(*c).unwrap_or(0)).collect()
}

/// HDG, ALT and V/S are wired with their halves one digit apart: n + 1 bytes.
fn encode_swapped(n: usize, text: &str) -> Vec<u8> {
    let mut d: Vec<u8> = encode(n, text).into_iter().map(|b| b.rotate_left(4)).collect();
    d.push(0);
    for i in 0..n {
        d[n - i] = (d[n - i] & 0x0F) | (d[n - 1 - i] & 0xF0);
        d[n - 1 - i] &= 0x0F;
    }
    d
}

/// The EFIS digits take their segments in another order.
fn encode_efis(text: &str) -> Vec<u8> {
    const MAP: [(u8, u8); 8] = [
        (0x08, 0x01),
        (0x04, 0x02),
        (0x02, 0x04),
        (0x10, 0x08),
        (0x80, 0x10),
        (0x40, 0x20),
        (0x20, 0x40),
        (0x01, 0x80),
    ];
    encode(4, text)
        .into_iter()
        .map(|b| MAP.iter().filter(|(from, _)| b & from != 0).fold(0, |acc, (_, to)| acc | to))
        .collect()
}

/// What the glass shows: the text of each window (digits, a few letters, "-").
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Glass {
    pub spd: String,
    /// a dot after SPD's first digit, and MACH above it in place of SPD
    pub spd_dot: bool,
    pub hdg: String,
    pub alt: String,
    pub vs: String,
    /// the sign in front of V/S: Some(true) +, Some(false) -
    pub vs_sign: Option<bool>,
    pub baro: [String; 2],
    /// a dot after the second digit (as for inches of mercury)
    pub baro_dot: [bool; 2],
    /// all dark
    pub off: bool,
}

/// The two FCU glass reports: the segments, then the commit.
fn fcu_reports(g: &Glass, n: u8) -> [[u8; LEN]; 2] {
    let spd = encode(3, &g.spd);
    let hdg = encode_swapped(3, &g.hdg);
    let alt = encode_swapped(5, &g.alt);
    let vs = encode_swapped(4, &g.vs);
    // the words: SPD or MACH, HDG, ALT, V/S, and the middle window's HDG and V/S; the dot; the V/S sign
    let (mut h3, mut h0, mut a5, mut a4, mut a0, mut v2, mut v0, mut s1) = (0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8);
    if !g.off {
        h3 |= if g.spd_dot { 0x04 } else { 0x08 };
        s1 |= if g.spd_dot { 0x01 } else { 0 };
        h0 |= 0x80;
        a5 |= 0x08 | 0x04;
        a4 |= 0x10;
        v0 |= 0x40;
        match g.vs_sign {
            Some(true) => {
                a0 |= 0x10;
                v2 |= 0x20;
            }
            Some(false) => a0 |= 0x10,
            None => {}
        }
    }
    let blank = |d: &[u8]| if g.off { vec![0u8; d.len()] } else { d.to_vec() };
    let (spd, hdg, alt, vs) = (blank(&spd), blank(&hdg), blank(&alt), blank(&vs));
    let mut r = [0u8; LEN];
    let head =
        [0xF0, 0x00, n, 0x31, 0x10, 0xBB, 0x00, 0x00, 0x02, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x02, 0x00, 0x00, 0x20];
    r[..head.len()].copy_from_slice(&head);
    let body = [
        spd[2],
        spd[1] | s1,
        spd[0],
        hdg[3] | h3,
        hdg[2],
        hdg[1],
        hdg[0] | h0,
        alt[5] | a5,
        alt[4] | a4,
        alt[3],
        alt[2],
        alt[1],
        alt[0] | vs[4] | a0,
        vs[3],
        vs[2] | v2,
        vs[1],
        vs[0] | v0,
    ];
    r[25..25 + body.len()].copy_from_slice(&body);
    let mut commit = [0u8; LEN];
    commit[..16].copy_from_slice(&[
        0xF0, 0x00, n, 0x11, 0x10, 0xBB, 0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x02, 0x00,
    ]);
    [r, commit]
}

/// The two glass reports for one EFIS (0 left, 1 right).
fn efis_reports(g: &Glass, side: usize, n: u8) -> [[u8; LEN]; 2] {
    let id = if side == 0 { 0x0D } else { 0x0E };
    let d = if g.off { vec![0; 4] } else { encode_efis(&g.baro[side]) };
    let dot = if g.baro_dot[side] && !g.off { 0x80 } else { 0 };
    let mut r = [0u8; LEN];
    let head = [0xF0, 0x00, n, 0x1A, id, 0xBF, 0x00, 0x00, 0x02, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x1D, 0x00, 0x00, 0x09];
    r[..head.len()].copy_from_slice(&head);
    r[25..30].copy_from_slice(&[d[3], d[2] | dot, d[1], d[0], 0]);
    let mut commit = [0u8; LEN];
    commit[..16]
        .copy_from_slice(&[0xF0, 0x00, n, 0x11, id, 0xBF, 0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x4C, 0x0C, 0x1D, 0x00]);
    [r, commit]
}

fn lamp_report(part: Part, lamp: u8, level: u8) -> [u8; LEN] {
    let mut r = [0u8; LEN];
    let id = part.id();
    r[..9].copy_from_slice(&[0x02, id[0], id[1], 0x00, 0x00, 0x03, 0x49, lamp, level]);
    r
}

/// The only reports that may leave: a lamp command to one of the three parts, or one of the four glass reports.
fn allowed(r: &[u8]) -> bool {
    let part = |a: u8, b: u8| matches!((a, b), (0x10, 0xBB) | (0x0D, 0xBF) | (0x0E, 0xBF));
    match r.first() {
        Some(0x02) => hid::is_lamp_report(r) && part(r[1], r[2]),
        Some(0xF0) => {
            r.len() >= 16
                && r[1] == 0
                && matches!(
                    (r[3], r[4], r[5], r[8]),
                    (0x31, 0x10, 0xBB, 0x02) | (0x1A, 0x0D | 0x0E, 0xBF, 0x02) | (0x11, _, _, 0x03)
                )
                && part(r[4], r[5])
        }
        _ => false,
    }
}

// ------------------------------------------------------------------------------------------------- the wire

struct Port {
    h: HANDLE,
    len: usize,
    counter: u8,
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
        if len < LEN {
            log::warn!("FCU: its output report is {len} bytes, too short for the glass, so nothing is sent to it");
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(Port { h, len, counter: 1 })
    }

    fn write(&self, r: &[u8]) -> bool {
        if !allowed(r) {
            log::error!("FCU: refused to send a report that isn't a lamp or the glass");
            return false;
        }
        let mut buf = r.to_vec();
        buf.resize(self.len, 0);
        let mut written = 0u32;
        unsafe {
            WriteFile(self.h, buf.as_ptr(), buf.len() as u32, &mut written, std::ptr::null_mut()) != 0
                && written as usize == buf.len()
        }
    }

    fn next(&mut self) -> u8 {
        let n = self.counter;
        self.counter = if n == 255 { 1 } else { n + 1 };
        n
    }

    fn lamp(&self, part: Part, lamp: u8, level: u8) -> bool {
        self.write(&lamp_report(part, lamp, level))
    }

    fn fcu_glass(&mut self, g: &Glass) -> bool {
        let n = self.next();
        fcu_reports(g, n).iter().all(|r| self.write(r))
    }

    fn efis_glass(&mut self, g: &Glass, side: usize) -> bool {
        let n = self.next();
        efis_reports(g, side, n).iter().all(|r| self.write(r))
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}

// ------------------------------------------------------------------------------------------------- the worker

/// The lights: the levels, then the lamps that are on (by their id in LAMPS).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lamps {
    pub backlight: u8,
    pub glass: u8,
    pub level: u8,
    pub lit: Vec<&'static str>,
}

fn send_lamps(port: &Port, efis: [bool; 2], want: &Lamps, had: Option<&Lamps>) -> bool {
    let mut parts = vec![Part::Fcu];
    if efis[0] {
        parts.push(Part::EfisL);
    }
    if efis[1] {
        parts.push(Part::EfisR);
    }
    let mut ok = true;
    for p in &parts {
        if had.map(|h| h.backlight) != Some(want.backlight) {
            ok = ok && port.lamp(*p, BACKLIGHT, want.backlight);
            if *p == Part::Fcu {
                ok = ok && port.lamp(*p, EXPED_BACKLIGHT, want.backlight);
            }
        }
        if had.map(|h| h.glass) != Some(want.glass) {
            ok = ok && port.lamp(*p, GLASS_LIGHT, want.glass);
        }
        if had.map(|h| h.level) != Some(want.level) {
            ok = ok && port.lamp(*p, GREEN_LEVEL, want.level);
        }
    }
    for (part, lamp, id, _) in LAMPS.iter().filter(|l| parts.contains(&l.0)) {
        let on = want.lit.contains(id);
        if ok && had.map(|h| h.lit.contains(id)) != Some(on) {
            ok = port.lamp(*part, *lamp, on as u8);
        }
    }
    ok
}

struct St {
    glass: Glass,
    lamps: Lamps,
    stop: bool,
    gone: bool,
    connected: Option<(String, [bool; 2])>,
}

pub enum Event {
    Key(u16, bool),
    Attached,
    Detached,
}

pub struct Fcu {
    st: Arc<(Mutex<St>, Condvar)>,
    rx: Receiver<Event>,
    reading: Arc<AtomicIsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Fcu {
    pub fn new(lamps: Lamps) -> Fcu {
        let st = Arc::new((
            Mutex::new(St { glass: Glass::default(), lamps, stop: false, gone: false, connected: None }),
            Condvar::new(),
        ));
        let (tx, rx) = channel();
        let reading = Arc::new(AtomicIsize::new(0));
        let (st2, reading2) = (st.clone(), reading.clone());
        let thread = std::thread::Builder::new().name("fcu".into()).spawn(move || work(st2, tx, reading2)).ok();
        Fcu { st, rx, reading, thread }
    }

    pub fn show(&self, glass: &Glass, lamps: &Lamps) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.glass != *glass || s.lamps != *lamps {
            s.glass = glass.clone();
            s.lamps = lamps.clone();
            c.notify_all();
        }
    }

    /// What's connected: its name, and whether each EFIS is there.
    pub fn connected(&self) -> Option<(String, [bool; 2])> {
        self.st.0.lock().unwrap().connected.clone()
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Blank the glass and put the button lamps out (they'd go on showing the last of it), then stop.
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

fn find() -> Option<(String, &'static str, [bool; 2])> {
    for p in hid::device_paths() {
        let low = p.to_lowercase();
        for (pid, name, l, r) in MODELS {
            if low.contains(&format!("vid_{VID:04x}&pid_{pid:04x}")) {
                return Some((p, name, [l, r]));
            }
        }
    }
    None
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
        let Some((path, name, efis)) = found else {
            let s = m.lock().unwrap();
            let _ = c.wait_timeout_while(s, Duration::from_secs_f64(LOOK_AGAIN_S), |s| !s.stop);
            continue;
        };
        let Some(mut port) = Port::open(&path) else {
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
                .name("fcu-keys".into())
                .spawn(move || {
                    // switches held in a position read as down from the start: only what goes down after is a press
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
        log::info!("{name} found ({path})");
        m.lock().unwrap().connected = Some((name.to_string(), efis));
        let _ = tx.send(Event::Attached);
        let mut painted: Option<Glass> = None;
        let mut lit: Option<Lamps> = None;
        loop {
            let (glass, lamps, stop, gone) = {
                let s = m.lock().unwrap();
                let s = c
                    .wait_while(s, |s| {
                        !s.stop && !s.gone && Some(&s.glass) == painted.as_ref() && Some(&s.lamps) == lit.as_ref()
                    })
                    .unwrap();
                (s.glass.clone(), s.lamps.clone(), s.stop, s.gone)
            };
            if stop {
                let dark = Glass { off: true, ..Default::default() };
                let _ = port.fcu_glass(&dark);
                for (side, here) in efis.iter().enumerate() {
                    if *here {
                        let _ = port.efis_glass(&dark, side);
                    }
                }
                let _ = send_lamps(&port, efis, &Lamps { lit: Vec::new(), ..lamps }, lit.as_ref());
                log::info!("{name}: glass blanked, button lamps out");
                return;
            }
            if gone {
                break;
            }
            let mut ok = true;
            if Some(&lamps) != lit.as_ref() {
                ok = send_lamps(&port, efis, &lamps, lit.as_ref());
                lit = Some(lamps);
            }
            if ok && Some(&glass) != painted.as_ref() {
                let had = painted.clone().unwrap_or(Glass { spd: "?".into(), ..Default::default() });
                if had.spd != glass.spd
                    || had.spd_dot != glass.spd_dot
                    || had.hdg != glass.hdg
                    || had.alt != glass.alt
                    || had.vs != glass.vs
                    || had.vs_sign != glass.vs_sign
                    || had.off != glass.off
                    || painted.is_none()
                {
                    ok = port.fcu_glass(&glass);
                }
                for (side, here) in efis.iter().enumerate() {
                    let changed = painted.is_none()
                        || had.baro[side] != glass.baro[side]
                        || had.baro_dot[side] != glass.baro_dot[side]
                        || had.off != glass.off;
                    if ok && *here && changed {
                        ok = port.efis_glass(&glass, side);
                    }
                }
                painted = Some(glass);
            }
            if !ok {
                break;
            }
        }
        log::info!("{name} disconnected");
        m.lock().unwrap().connected = None;
        let _ = tx.send(Event::Detached);
        let h = reading.swap(0, Ordering::SeqCst);
        if h != 0 {
            hid::cancel(h as HANDLE);
        }
    }
}

// ------------------------------------------------------------------------------------------------- what it shows

/// The glass's windows: config key, title, places.
pub const WINDOWS: [(&str, &str, usize); 6] = [
    ("spd", "SPD", 3),
    ("hdg", "HDG", 3),
    ("alt", "ALT", 5),
    ("vs", "V/S", 4),
    ("baro_l", "Left EFIS", 4),
    ("baro_r", "Right EFIS", 4),
];

fn pct(cfg: &Json, key: &str, default: f64) -> u8 {
    (cfg[key].as_f64().unwrap_or(default).clamp(0.0, 100.0) * 2.55).round() as u8
}

/// A window's text: a number fitted to its places (rounded; "-" while what it reads is missing), or a text as it is.
fn fit(v: Option<Value>, places: usize) -> String {
    match v {
        None => "-".repeat(places),
        Some(Value::Num(n)) => {
            let t = format!("{:.0}", n.abs());
            if t.len() > places {
                "9".repeat(places)
            } else {
                t
            }
        }
        Some(Value::Bool(b)) => (b as u8).to_string(),
        Some(v) => v.text().to_uppercase(),
    }
}

pub struct FcuUi {
    /// each window's binding, in WINDOWS' order
    pub windows: Vec<Binding>,
    /// each lamp's binding, in LAMPS' order
    pub lamps: Vec<Binding>,
    pub levels: Lamps,
    pub binds: BTreeMap<u16, String>,
    pub last_key: Option<u16>,
}

impl FcuUi {
    pub fn new(cfg: &Json) -> FcuUi {
        let p = games::star_citizen();
        let windows = WINDOWS
            .iter()
            .enumerate()
            .map(|(i, (key, _, _))| Binding::from_cfg(&cfg[*key], &p.fcu_numbers, &p.fcu_numbers.default_at(i), 0))
            .collect();
        let lamps = LAMPS
            .iter()
            .enumerate()
            .map(|(i, l)| Binding::from_cfg(&cfg["lamps"][l.2], &p.fcu_lamps, &p.fcu_lamps.default_at(i), 0))
            .collect();
        let mut binds = BTreeMap::new();
        for (k, v) in cfg["keys"].as_object().into_iter().flatten() {
            match (k.trim().parse::<u16>(), v.as_str()) {
                (Ok(n), Some(combo)) if KEYS.iter().any(|key| key.0 == n) && !combo.trim().is_empty() => {
                    binds.insert(n, combo.trim().to_string());
                }
                (Err(_), _) => log::warn!("FCU: config.json \"keys\" are button numbers, not {k:?}"),
                _ => {}
            }
        }
        FcuUi {
            windows,
            lamps,
            levels: Lamps {
                backlight: pct(cfg, "backlight", 60.0),
                glass: pct(cfg, "brightness", 80.0),
                level: pct(cfg, "lamp_level", 80.0),
                lit: Vec::new(),
            },
            binds,
            last_key: None,
        }
    }

    pub fn on_key(&mut self, n: u16, down: bool, game_in_front: bool) -> Option<String> {
        if !down {
            return None;
        }
        self.last_key = Some(n);
        log::debug!("FCU {}", key_title(n));
        self.binds.get(&n).filter(|_| game_in_front).cloned()
    }

    /// What the glass and the lamps show now.
    pub fn now(&self, s: &Signals) -> (Glass, Lamps) {
        let value = |i: usize| self.windows[i].value(s);
        let mut g = Glass::default();
        // SPD: three digits; past 999 (m/s) it shows km/s, 1.23, with MACH lit above it
        match value(0) {
            Some(Value::Num(n)) if n.abs() >= 999.5 => {
                g.spd = format!("{:.0}", (n.abs() / 10.0).min(999.0));
                g.spd_dot = true;
            }
            v => g.spd = fit(v, 3),
        }
        g.hdg = fit(value(1), 3);
        // ALT: five digits; past 99,999 (m) it shows km
        g.alt = match value(2) {
            Some(Value::Num(n)) if n.abs() >= 99_999.5 => format!("{:.0}", (n.abs() / 1000.0).min(99_999.0)),
            v => fit(v, 5),
        };
        let vs = value(3);
        g.vs_sign = match &vs {
            Some(Value::Num(n)) if n.round() != 0.0 => Some(*n > 0.0),
            _ => None,
        };
        g.vs = fit(vs, 4);
        for (side, baro) in g.baro.iter_mut().enumerate() {
            *baro = fit(value(4 + side), 4);
        }
        let lamps = Lamps {
            lit: LAMPS.iter().zip(&self.lamps).filter(|(_, b)| b.lit(s)).map(|(l, _)| l.2).collect(),
            ..self.levels.clone()
        };
        (g, lamps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lamps_and_the_glass_go_out() {
        let g =
            Glass { spd: "250".into(), hdg: "90".into(), alt: "12000".into(), vs: "15".into(), ..Default::default() };
        for r in fcu_reports(&g, 7).iter().chain(efis_reports(&g, 0, 8).iter()).chain(efis_reports(&g, 1, 9).iter()) {
            assert!(allowed(r), "{:02x?}", &r[..16]);
        }
        for p in [Part::Fcu, Part::EfisL, Part::EfisR] {
            assert!(allowed(&lamp_report(p, 3, 1)));
        }
        let mut other = fcu_reports(&g, 7)[0];
        other[3] = 0x32;
        assert!(!allowed(&other), "another glass command");
        let mut ecam = lamp_report(Part::Fcu, 3, 1);
        ecam[1] = 0x70;
        assert!(!allowed(&ecam), "another panel's lamp");
        assert!(!allowed(&[0x01, 0, 0]), "another report");
    }

    #[test]
    fn digits_as_the_reference_draws_them() {
        assert_eq!(encode(3, "250"), vec![0xFA, 0xBC, 0xD6], "the last digit first");
        assert_eq!(encode(3, "7"), vec![0xE0, 0, 0], "right aligned");
        // swapped: nibbles exchanged, then each digit's high half moved up one byte
        assert_eq!(encode_swapped(3, "1"), vec![0x06, 0x00, 0x00, 0x00]);
        assert_eq!(encode_efis("8"), vec![0x7F, 0, 0, 0]);
    }

    #[test]
    fn the_reports_have_the_fixed_headers() {
        let g = Glass { spd: "250".into(), ..Default::default() };
        let [data, commit] = fcu_reports(&g, 5);
        assert_eq!(&data[..6], &[0xF0, 0x00, 5, 0x31, 0x10, 0xBB]);
        assert_eq!((data[25], data[27]), (0xD6, 0xFA), "SPD: first digit, last digit");
        assert_eq!(&commit[..9], &[0xF0, 0x00, 5, 0x11, 0x10, 0xBB, 0, 0, 0x03]);
        let [e, ec] = efis_reports(&Glass { baro: ["1013".into(), String::new()], ..Default::default() }, 0, 6);
        assert_eq!(&e[..6], &[0xF0, 0x00, 6, 0x1A, 0x0D, 0xBF]);
        assert_eq!(&ec[12..14], &[0x4C, 0x0C]);
    }

    #[test]
    fn speed_past_999_is_km_per_s() {
        let ui = FcuUi::new(&serde_json::json!({}));
        let mut s = Signals::default();
        s.num("ship.speed", Some(1234.0));
        s.num("ship.heading", Some(87.0));
        s.num("ship.altitude", Some(250_000.0));
        s.num("ship.vsi", Some(-12.0));
        let (g, _) = ui.now(&s);
        assert_eq!((g.spd.as_str(), g.spd_dot), ("123", true));
        assert_eq!(g.hdg, "87");
        assert_eq!(g.alt, "250");
        assert_eq!((g.vs.as_str(), g.vs_sign), ("12", Some(false)));
    }

    #[test]
    fn every_window_and_lamp_has_a_default() {
        let p = games::star_citizen();
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        for i in 0..WINDOWS.len() {
            assert!(p.fcu_numbers.choice(&p.fcu_numbers.default_at(i)).is_some(), "window {i}");
        }
        for (i, l) in LAMPS.iter().enumerate() {
            assert!(p.fcu_lamps.choice(&p.fcu_lamps.default_at(i)).is_some(), "lamp {}", l.2);
        }
    }

    /// On the real FCU, read only: press each key or turn each knob when it's named, to check KEYS. Run with:
    /// cargo test --release fcu_key_capture -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fcu_key_capture() {
        use std::io::Write;
        let (path, name, efis) = find().expect("no FCU connected");
        let mut rd = hid::Reader::open(&path).expect("the FCU can't be read");
        let (tx, rx) = channel::<Vec<u16>>();
        std::thread::spawn(move || {
            while let Some((now, _)) = rd.read() {
                if tx.send(now).is_err() {
                    return;
                }
            }
        });
        println!("{name} found. Use each control when it's named; nothing for 8 s skips it.\n");
        let mut out = Vec::new();
        let mut held: Vec<u16> = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        let here = |n: u16| n <= 32 || (n <= 64 && efis[0]) || (n > 64 && efis[1]);
        for (n, label) in KEYS.iter().filter(|k| here(k.0)) {
            print!("{label} ... ");
            let _ = std::io::stdout().flush();
            while let Ok(now) = rx.try_recv() {
                held = now;
            }
            let mut got: Vec<u16> = Vec::new();
            let until = std::time::Instant::now() + Duration::from_secs(8);
            while let Ok(now) = rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                for k in now.iter().filter(|k| !held.contains(k)) {
                    if !got.contains(k) {
                        got.push(*k);
                    }
                }
                held = now;
                if !got.is_empty() {
                    std::thread::sleep(Duration::from_millis(600));
                    while let Ok(now) = rx.try_recv() {
                        held = now;
                    }
                    break;
                }
            }
            let verdict = match got.as_slice() {
                [] => "skipped".to_string(),
                [k] if k == n => format!("button {k}, as listed"),
                other => format!("buttons {other:?}, NOT button {n} as listed"),
            };
            println!("{verdict}");
            out.push(serde_json::json!({"key": label, "listed": n, "got": got}));
        }
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("fcu-keys.json");
        std::fs::write(&file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        println!("\nSaved to {}", file.display());
    }

    /// On the real FCU, with the app closed and someone watching: backlights, then each window of the glass, then the
    /// button lamps, then all dark. Only lamp and glass reports are sent. Run with:
    /// cargo test --release fcu_glass_check -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fcu_glass_check() {
        let wait = |s: u64| std::thread::sleep(Duration::from_secs(s));
        let (path, name, efis) = find().expect("no FCU connected");
        let mut port = Port::open(&path).expect("the FCU can't be opened");
        let step = |what: &str| {
            let (h, m, sec) = crate::util::local_hms(crate::util::now());
            println!("{h:02}:{m:02}:{sec:02}  {what}");
        };
        let parts: Vec<Part> = [(true, Part::Fcu), (efis[0], Part::EfisL), (efis[1], Part::EfisR)]
            .iter()
            .filter(|(here, _)| *here)
            .map(|(_, p)| *p)
            .collect();
        println!("{name} found. Starting in 5 s.");
        wait(5);
        step("1/6: backlights and glass light at half, the glass blank (6 s)");
        for p in &parts {
            assert!(
                port.lamp(*p, BACKLIGHT, 128) && port.lamp(*p, GLASS_LIGHT, 128) && port.lamp(*p, GREEN_LEVEL, 255)
            );
        }
        let mut g = Glass::default();
        assert!(port.fcu_glass(&g));
        wait(6);
        step("2/6: SPD 250, HDG 90, ALT 12000, V/S +15, with SPD HDG ALT V/S above them (8 s)");
        g = Glass {
            spd: "250".into(),
            hdg: "90".into(),
            alt: "12000".into(),
            vs: "15".into(),
            vs_sign: Some(true),
            ..g
        };
        assert!(port.fcu_glass(&g));
        wait(8);
        step("3/6: SPD 1.23 with MACH, V/S -15 (8 s)");
        g = Glass { spd: "123".into(), spd_dot: true, vs_sign: Some(false), ..g };
        assert!(port.fcu_glass(&g));
        wait(8);
        if efis[0] || efis[1] {
            step("4/6: EFIS: left 1013, right 29.92 (8 s)");
            g.baro = ["1013".into(), "2992".into()];
            g.baro_dot = [false, true];
            for side in (0..2).filter(|i| efis[*i]) {
                assert!(port.efis_glass(&g, side));
            }
            wait(8);
        }
        step("5/6: every button lamp (8 s)");
        for (part, lamp, _, _) in LAMPS.iter().filter(|l| parts.contains(&l.0)) {
            assert!(port.lamp(*part, *lamp, 1));
        }
        wait(8);
        step("6/6: all dark: glass blank, button lamps out; backlights stay at half");
        for (part, lamp, _, _) in LAMPS.iter().filter(|l| parts.contains(&l.0)) {
            assert!(port.lamp(*part, *lamp, 0));
        }
        let dark = Glass { off: true, ..Default::default() };
        assert!(port.fcu_glass(&dark));
        for side in (0..2).filter(|i| efis[*i]) {
            assert!(port.efis_glass(&dark, side));
        }
    }
}
