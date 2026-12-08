//! The WinWing (WINCTRL) CarrierAce UFC and the HUD control panel above it: one USB device, two parts.
//!
//! The UFC's glass is a segment display, not a screen: a 96-byte buffer of segments, written four bytes at a time with
//! SET_LCDS (0x4c), which the panel keeps until it's switched off. A character is a set of bit indices scattered across
//! that buffer, so a host copy of the whole buffer is kept and only the four-byte groups that changed are sent. The
//! glass has a scratchpad (two letters and seven digits), five option windows (a ":" cue and four letters each) and two
//! COMM channel windows (1 to 20).
//!
//! The segment map, assets/ufc/ufc1.json, and the protocol are cbass2404/dcs-signal-converter's (MIT), captured from
//! SimAppPro driving a CarrierAce UFC. The UFC 2 (USB PID BBDE) answers as part 0xBBD0 instead of the UFC's 0xBED0 and
//! takes the same commands: its lamps were checked on hardware, and SimAppPro drives both with the same screen map.
//!
//! Only SET_LEDX (0x49) and SET_LCDS (0x4c) ever leave here; both only last until the panel is switched off.
use crate::hid;
use crate::util::Json;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

pub const VID: u16 = 0x4098;
/// (USB product id, name, the UFC's part id)
pub const MODELS: [(u16, &str, u32); 2] = [(0xBBDE, "UFC 2", 0xBBD0), (0xBEDE, "UFC", 0xBED0)];
/// The HUD control panel under the same USB device. Its one lamp is index 1 (there is no index 0).
const HUD_PART: u32 = 0xBE0E;
const UFC_PANEL_LIGHT: u8 = 0;
const UFC_GLASS_LIGHT: u8 = 1;
const HUD_PANEL_LIGHT: u8 = 1;
const BUFFER: usize = 96;
const GROUP: usize = 4;
const LOOK_AGAIN_S: f64 = 3.0;

// ------------------------------------------------------------------------------------------------- the glass

struct Cell {
    shape: String,
    width: usize,
    segments: Vec<usize>,
}

struct Map {
    cells: Vec<Cell>,
    /// shape -> glyph -> slots
    glyphs: std::collections::HashMap<String, std::collections::HashMap<String, Vec<usize>>>,
    /// what a value is written as on a two-character cell: "12" -> "`2"
    spellings: std::collections::HashMap<String, String>,
}

fn map() -> &'static Map {
    static M: OnceLock<Map> = OnceLock::new();
    M.get_or_init(|| {
        let d: Json = serde_json::from_str(include_str!("../assets/ufc/ufc1.json")).unwrap_or(Json::Null);
        let disp = &d["displays"][0];
        let cells = disp["cells"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|c| Cell {
                        shape: c["shape"].as_str().unwrap_or("").to_string(),
                        width: c["width"].as_u64().unwrap_or(1) as usize,
                        segments: c["segments"]
                            .as_array()
                            .map(|s| s.iter().filter_map(|v| v.as_u64()).map(|v| v as usize).collect())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut glyphs = std::collections::HashMap::new();
        for (shape, table) in disp["glyphs"].as_object().into_iter().flatten() {
            let mut t = std::collections::HashMap::new();
            for (k, v) in table.as_object().into_iter().flatten() {
                t.insert(
                    k.clone(),
                    v.as_array()
                        .map(|s| s.iter().filter_map(|x| x.as_u64()).map(|x| x as usize).collect())
                        .unwrap_or_default(),
                );
            }
            glyphs.insert(shape.clone(), t);
        }
        let spellings = disp["spellings"]
            .as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default();
        Map { cells, glyphs, spellings }
    })
}

/// The slots a value lights on a cell: the value fitted to the cell's width first, then looked up upper case and as
/// given, the cell's preferred form first (a wide cell its full width; an ordinary one a lone character spaced, the
/// form the vendor uses for digits), then the bare value. None if the glass can't draw it.
fn slots(cell: &Cell, value: &str) -> Option<Vec<usize>> {
    let m = map();
    let table = m.glyphs.get(&cell.shape)?;
    let trimmed = value.trim();
    let fitted = if cell.width > 1 {
        let t: String = trimmed.chars().rev().take(cell.width).collect::<Vec<_>>().into_iter().rev().collect();
        let t = m.spellings.get(&t).cloned().unwrap_or(t);
        format!("{t:>w$}", w = cell.width)
    } else {
        format!(" {trimmed}")
    };
    if trimmed.is_empty() {
        return Some(Vec::new());
    }
    for v in [trimmed.to_uppercase(), trimmed.to_string()] {
        let fit = if cell.width > 1 { fitted.clone() } else { format!(" {v}") };
        for key in [fit, v.clone()] {
            if let Some(s) = table.get(&key) {
                return Some(s.clone());
            }
        }
    }
    None
}

/// What the glass shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Glass {
    /// the scratchpad's two letters, left of the number
    pub mark: String,
    /// the scratchpad number, right aligned on seven digits
    pub number: String,
    /// the five option windows: four letters, and whether the ":" cue is lit
    pub options: [(String, bool); 5],
    /// the two COMM windows, 1 to 20 (0 shows as 0)
    pub comm: [Option<u32>; 2],
}

impl Glass {
    /// The segment buffer that shows it.
    pub fn buffer(&self) -> [u8; BUFFER] {
        let m = map();
        let mut buf = [0u8; BUFFER];
        let mut put = |cell: usize, value: &str| {
            let Some(c) = m.cells.get(cell) else { return };
            let lit = slots(c, value).unwrap_or_default();
            for slot in lit {
                if let Some(&bit) = c.segments.get(slot) {
                    if bit / 8 < BUFFER {
                        buf[bit / 8] |= 1 << (bit % 8);
                    }
                }
            }
        };
        let mark: Vec<char> = format!("{:<2}", self.mark).chars().take(2).collect();
        put(0, &mark[0].to_string());
        put(1, &mark[1].to_string());
        let number: Vec<char> = self.number.chars().rev().take(7).collect::<Vec<_>>().into_iter().rev().collect();
        let pad = 7 - number.len();
        for (i, ch) in number.iter().enumerate() {
            put(2 + pad + i, &ch.to_string());
        }
        for (k, (label, cue)) in self.options.iter().enumerate() {
            let base = 9 + k * 5;
            put(base, if *cue { ":" } else { " " });
            for (i, ch) in label.chars().take(4).enumerate() {
                put(base + 1 + i, &ch.to_string());
            }
        }
        for (k, v) in self.comm.iter().enumerate() {
            if let Some(n) = v {
                put(34 + k, &n.min(&20).to_string());
            }
        }
        buf
    }
}

// ------------------------------------------------------------------------------------------------- the wire

fn frame(part: u32, data: &[u8], len: usize) -> Vec<u8> {
    let mut r = vec![0u8; len.max(14)];
    r[0] = 0x02;
    r[1..5].copy_from_slice(&part.to_le_bytes());
    r[5] = data.len() as u8;
    r[6..6 + data.len()].copy_from_slice(data);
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
            log::warn!("UFC: its output report is {len} bytes, too short for a command, so nothing is sent to it");
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(Port { h, len })
    }

    /// SET_LEDX or SET_LCDS, nothing else.
    fn send(&self, part: u32, data: &[u8]) -> bool {
        if !matches!(data.first(), Some(0x49) | Some(0x4c)) {
            log::error!("UFC: refused to send a command that isn't a lamp or the glass");
            return false;
        }
        let r = frame(part, data, self.len);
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

#[derive(Clone, PartialEq, Debug)]
pub struct Lamps {
    pub glass: u8,
    pub panel: u8,
    pub hud: u8,
}

struct St {
    want: Glass,
    lamps: Lamps,
    stop: bool,
    gone: bool,
    connected: Option<String>,
}

pub enum Event {
    /// button number (1-based, as Windows numbers them), down or up
    Key(u16, bool),
    /// a knob (an axis of the joystick report, in Windows' order) moved: where it is now, 0 to 1
    Axis(usize, f64),
    Attached,
    Detached,
}

pub struct Ufc {
    st: Arc<(Mutex<St>, Condvar)>,
    rx: Receiver<Event>,
    reading: Arc<AtomicIsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Ufc {
    pub fn new(lamps: Lamps) -> Ufc {
        let st = Arc::new((
            Mutex::new(St { want: Glass::default(), lamps, stop: false, gone: false, connected: None }),
            Condvar::new(),
        ));
        let (tx, rx) = channel();
        let reading = Arc::new(AtomicIsize::new(0));
        let (st2, reading2) = (st.clone(), reading.clone());
        let thread = std::thread::Builder::new().name("ufc".into()).spawn(move || work(st2, tx, reading2)).ok();
        Ufc { st, rx, reading, thread }
    }

    pub fn show(&self, glass: &Glass) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.want != *glass {
            s.want = glass.clone();
            c.notify_all();
        }
    }

    pub fn set_lamps(&self, lamps: Lamps) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.lamps != lamps {
            s.lamps = lamps;
            c.notify_all();
        }
    }

    pub fn connected(&self) -> Option<String> {
        self.st.0.lock().unwrap().connected.clone()
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Blank the glass (it keeps whatever it was last sent), then stop. The backlights are left as they are.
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

fn find() -> Option<(String, &'static str, u32)> {
    for p in hid::device_paths() {
        let low = p.to_lowercase();
        for (pid, name, part) in MODELS {
            if low.contains(&format!("vid_{VID:04x}&pid_{pid:04x}")) {
                return Some((p, name, part));
            }
        }
    }
    None
}

fn send_lamps(port: &Port, part: u32, l: &Lamps) -> bool {
    port.send(part, &[0x49, UFC_PANEL_LIGHT, l.panel])
        && port.send(part, &[0x49, UFC_GLASS_LIGHT, l.glass])
        && port.send(HUD_PART, &[0x49, HUD_PANEL_LIGHT, l.hud])
}

/// Send the groups of `want` that differ from `have` (every group when there's no `have`).
fn send_glass(port: &Port, part: u32, want: &[u8; BUFFER], have: Option<&[u8; BUFFER]>) -> bool {
    for g in 0..BUFFER / GROUP {
        let r = g * GROUP..(g + 1) * GROUP;
        if have.map(|h| h[r.clone()] != want[r.clone()]).unwrap_or(true) {
            let mut data = vec![0x4c, g as u8];
            data.extend_from_slice(&want[r]);
            if !port.send(part, &data) {
                return false;
            }
        }
    }
    true
}

/// The buttons down in a report 1 (bytes 1 to 16, 128 buttons): for the button capture test.
#[cfg(test)]
fn buttons_down(report: &[u8]) -> Vec<u16> {
    (1..=128u16)
        .filter(|n| report.get(1 + (*n as usize - 1) / 8).is_some_and(|b| b & (1 << ((*n as usize - 1) % 8)) != 0))
        .collect()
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
        let Some((path, name, part)) = found else {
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
                .name("ufc-keys".into())
                .spawn(move || {
                    // switches held in a position read as down from the start: only what goes down after is a press.
                    // Knobs likewise: only a turn counts, so a knob doesn't undo a level set in the editor until it's moved.
                    let mut before: Option<(Vec<u16>, Vec<f64>)> = None;
                    while let Some((now, axes)) = rd.read() {
                        if let Some((down, sent)) = &mut before {
                            for k in now.iter().filter(|k| !down.contains(k)) {
                                let _ = tx2.send(Event::Key(*k, true));
                            }
                            for k in down.iter().filter(|k| !now.contains(k)) {
                                let _ = tx2.send(Event::Key(*k, false));
                            }
                            *down = now;
                            for (i, (v, was)) in axes.iter().zip(sent.iter_mut()).enumerate() {
                                // half a percent of the knob's travel, so its jitter isn't a turn
                                if (v - *was).abs() > 0.01 {
                                    *was = *v;
                                    let _ = tx2.send(Event::Axis(i, ((v + 1.0) / 2.0).clamp(0.0, 1.0)));
                                }
                            }
                        } else {
                            before = Some((now, axes));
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
        m.lock().unwrap().connected = Some(name.to_string());
        let _ = tx.send(Event::Attached);
        let mut painted: Option<(Glass, [u8; BUFFER])> = None;
        let mut lit: Option<Lamps> = None;
        loop {
            let (want, lamps, stop, gone) = {
                let s = m.lock().unwrap();
                let s = c
                    .wait_while(s, |s| {
                        !s.stop
                            && !s.gone
                            && Some(&s.want) == painted.as_ref().map(|p| &p.0)
                            && Some(&s.lamps) == lit.as_ref()
                    })
                    .unwrap();
                (s.want.clone(), s.lamps.clone(), s.stop, s.gone)
            };
            if stop {
                let _ = send_glass(&port, part, &[0u8; BUFFER], None);
                log::info!("{name}: glass cleared");
                return;
            }
            if gone {
                break;
            }
            let mut ok = true;
            if Some(&lamps) != lit.as_ref() {
                ok = send_lamps(&port, part, &lamps);
                lit = Some(lamps);
            }
            if ok && Some(&want) != painted.as_ref().map(|p| &p.0) {
                let buf = want.buffer();
                ok = send_glass(&port, part, &buf, painted.as_ref().map(|p| &p.1));
                painted = Some((want, buf));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(buf: &[u8; BUFFER], cell: usize) -> Vec<usize> {
        let c = &map().cells[cell];
        (0..c.segments.len()).filter(|&i| buf[c.segments[i] / 8] >> (c.segments[i] % 8) & 1 == 1).collect()
    }

    #[test]
    fn the_map_loads() {
        assert_eq!(map().cells.len(), 36);
        assert!(map().glyphs["alnum16"].contains_key("A"));
    }

    #[test]
    fn letters_digits_and_the_cue() {
        let mut g = Glass::default();
        g.options[0] = ("GEAR".into(), true);
        g.number = "1234".into();
        let buf = g.buffer();
        assert_eq!(lit(&buf, 10), map().glyphs["alnum16"]["G"]);
        assert_eq!(lit(&buf, 9), vec![0]);
        // right aligned: 1234 in the last four of the seven digits
        assert_eq!(lit(&buf, 5), map().glyphs["digit7"]["1"]);
        assert_eq!(lit(&buf, 8), map().glyphs["digit7"]["4"]);
        assert!(lit(&buf, 2).is_empty());
    }

    #[test]
    fn comm_channels_are_spelled() {
        let g = Glass { comm: [Some(12), Some(3)], ..Default::default() };
        let buf = g.buffer();
        assert_eq!(lit(&buf, 34), {
            let mut v = map().glyphs["alnum16"]["`2"].clone();
            v.sort();
            v
        });
        assert_eq!(lit(&buf, 35), {
            let mut v = map().glyphs["alnum16"][" 3"].clone();
            v.sort();
            v
        });
    }

    #[test]
    fn blank_is_all_zero() {
        assert_eq!(Glass::default().buffer(), [0u8; BUFFER]);
    }

    #[test]
    fn only_lamps_and_the_glass_are_built() {
        let f = frame(0xBBD0, &[0x4c, 3, 1, 2, 3, 4], 14);
        assert_eq!(f, vec![0x02, 0xd0, 0xbb, 0, 0, 6, 0x4c, 3, 1, 2, 3, 4, 0, 0]);
    }

    /// On the real UFC, with the app closed: does the glass have segments the map doesn't know (corner pieces)?
    /// Lights only the bits no cell claims, then every bit, then only the claimed ones, then blanks the glass.
    /// Only SET_LCDS is sent, and the glass forgets it all when switched off. Run with:
    /// cargo test --release segment_survey -- --ignored --nocapture
    #[test]
    #[ignore]
    fn segment_survey() {
        let wait = |s: u64| std::thread::sleep(Duration::from_secs(s));
        let (path, name, part) = find().expect("no UFC connected");
        let port = Port::open(&path).expect("the UFC can't be opened");
        let mut claimed = [0u8; BUFFER];
        for c in &map().cells {
            for &b in &c.segments {
                claimed[b / 8] |= 1 << (b % 8);
            }
        }
        let unclaimed: [u8; BUFFER] = std::array::from_fn(|i| !claimed[i]);
        let show = |what: &str, buf: &[u8; BUFFER], secs: u64| {
            println!("{}  {what} ({secs} s)", chrono_now());
            assert!(send_glass(&port, part, buf, None), "a write failed");
            wait(secs);
        };
        println!("{name} found. Starting in 10 s.");
        wait(10);
        show(
            "1/3: ONLY the bits no character uses. Anything lit here is a segment the map doesn't know",
            &unclaimed,
            25,
        );
        show("2/3: EVERY bit", &[0xff; BUFFER], 15);
        show("3/3: only the bits the characters use (compare with 2/3)", &claimed, 15);
        show("blank", &[0; BUFFER], 0);
        println!("done: start the app again to redraw the glass");
    }

    /// On the real UFC: names each control in turn, waits for you to use it, and notes which buttons went down or up
    /// and which axes moved. Only reads; nothing is sent. Writes target/ufc-buttons.json. Run with:
    /// cargo test --release button_capture -- --ignored --nocapture
    #[test]
    #[ignore]
    fn button_capture() {
        use std::io::Write;
        const STEPS: &[&str] = &[
            "UFC option button 1 (top, beside the first option window)",
            "UFC option button 2",
            "UFC option button 3",
            "UFC option button 4",
            "UFC option button 5",
            "key 1",
            "key 2",
            "key 3",
            "key 4",
            "key 5",
            "key 6",
            "key 7",
            "key 8",
            "key 9",
            "key 0",
            "CLR",
            "ENT",
            "A/P",
            "IFF",
            "TCN",
            "ILS",
            "D/L",
            "BCN",
            "ON/OFF",
            "I/P",
            "EMCON",
            "ADF switch to 1",
            "ADF switch to the middle (OFF)",
            "ADF switch to 2",
            "ADF switch back to the middle",
            "COMM 1 channel knob: turn one click right",
            "COMM 1 channel knob: turn one click left",
            "COMM 1 channel knob: push or pull it",
            "COMM 2 channel knob: turn one click right",
            "COMM 2 channel knob: turn one click left",
            "COMM 2 channel knob: push or pull it",
            "COMM 1 volume knob: turn it a good way",
            "COMM 2 volume knob: turn it a good way",
            "UFC brightness knob: turn it a good way",
            "HUD: REJ switch to NORM",
            "HUD: REJ switch to REJ 1",
            "HUD: REJ switch to REJ 2",
            "HUD: REJ switch back to NORM",
            "HUD: DAY/NIGHT switch to DAY",
            "HUD: DAY/NIGHT switch to NIGHT",
            "HUD: video switch to W/B",
            "HUD: video switch to VID",
            "HUD: video switch to OFF",
            "HUD: ALT switch to BARO",
            "HUD: ALT switch to RDR",
            "HUD: attitude switch to INS",
            "HUD: attitude switch to AUTO",
            "HUD: attitude switch to STBY",
            "HUD: HDG switch left",
            "HUD: HDG switch right",
            "HUD: CRS switch left",
            "HUD: CRS switch right",
            "HUD: symbology brightness knob",
            "HUD: black level knob",
            "HUD: balance knob",
            "HUD: AOA indexer knob",
        ];
        let (path, name, _) = find().expect("no UFC connected");
        let rh = hid::open(&path, GENERIC_READ).expect("the UFC can't be read") as isize;
        let (tx, rx) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                let mut got = 0u32;
                if unsafe { ReadFile(rh as HANDLE, buf.as_mut_ptr(), buf.len() as u32, &mut got, std::ptr::null_mut()) }
                    == 0
                {
                    return;
                }
                if buf[0] == 1 && tx.send(buf[..got as usize].to_vec()).is_err() {
                    return;
                }
            }
        });
        let axes = |r: &[u8]| -> Vec<i32> {
            r.get(17..).unwrap_or(&[]).chunks(2).map(|c| c[0] as i32 | (*c.get(1).unwrap_or(&0) as i32) << 8).collect()
        };
        let mut last = rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| vec![1u8; 1]);
        println!("{name} found, {} byte reports. Held at the start: {:?}", last.len(), buttons_down(&last));
        println!("Use each control when it's named. Nothing for 12 s skips it.\n");
        let mut out = Vec::new();
        let steps: Vec<String> = STEPS
            .iter()
            .map(|s| s.to_string())
            .chain(std::iter::once("FREE: press anything the list missed (30 s)".into()))
            .collect();
        for step in &steps {
            let free = step.starts_with("FREE");
            print!("{step} ... ");
            let _ = std::io::stdout().flush();
            while rx.try_recv().map(|r| last = r).is_ok() {}
            let a0 = axes(&last);
            let (mut downs, mut ups, mut moved) = (Vec::<u16>::new(), Vec::<u16>::new(), Vec::<usize>::new());
            let first = std::time::Instant::now();
            let mut until: Option<std::time::Instant> = free.then(|| first + Duration::from_secs(30));
            loop {
                let deadline = until.unwrap_or(first + Duration::from_secs(12));
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                let Ok(r) = rx.recv_timeout(left) else { break };
                let (b, a) = (buttons_down(&r), axes(&r));
                let before = buttons_down(&last);
                for k in b.iter().filter(|k| !before.contains(k)) {
                    if !downs.contains(k) {
                        downs.push(*k);
                    }
                }
                for k in before.iter().filter(|k| !b.contains(k)) {
                    if !ups.contains(k) {
                        ups.push(*k);
                    }
                }
                for (i, (x, y)) in a.iter().zip(a0.iter()).enumerate() {
                    if (x - y).abs() > 3000 && !moved.contains(&i) {
                        moved.push(i);
                    }
                }
                last = r;
                if until.is_none() && (!downs.is_empty() || !ups.is_empty() || !moved.is_empty()) {
                    until = Some(std::time::Instant::now() + Duration::from_millis(1500));
                }
            }
            let held: Vec<u16> = buttons_down(&last);
            if downs.is_empty() && ups.is_empty() && moved.is_empty() {
                println!("skipped");
            } else {
                println!("down {downs:?}  up {ups:?}  axes {moved:?}  (held now {held:?})");
            }
            out.push(serde_json::json!({"control": step, "down": downs, "up": ups, "axes": moved, "held": held}));
        }
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("ufc-buttons.json");
        std::fs::write(&file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        println!("\nSaved to {}", file.display());
        unsafe { CloseHandle(rh as HANDLE) };
    }

    fn chrono_now() -> String {
        let (h, m, s) = crate::util::local_hms(crate::util::now());
        format!("{h:02}:{m:02}:{s:02}")
    }
}
