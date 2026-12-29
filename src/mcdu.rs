//! The WinWing (WINCTRL) MCDU: its 24x14 character screen and its keys.
//!
//! The panel draws text itself from a font it is sent, and keeps no font across a power cycle, so on every attach the
//! font goes up first (SimAppPro's own upload, replayed with our glyphs in it), then the grid is declared, then whole
//! screens are painted, each on report 0xf2. The glyphs are drawn here from the same font as the MFD pages.
//!
//! The protocol is cbass2404/dcs-signal-converter's notes (MIT, docs/PROTOCOL-WINCTRL.md, "Driving a text grid"),
//! which ported it from WwDevicesDotnet (BSD-3-Clause, Andrew Whewell and Laurent André); the upload's packet map,
//! assets/mcdu/font-packet-map-3x31.json, is theirs. See THIRD-PARTY-NOTICES.md.
//!
//! Only three kinds of report ever leave here: 64-byte screen reports (0xf0, 0xf2) and SET_LEDX (0x49) on report 0x02,
//! which only sets a lamp until the panel is switched off. Nothing persistent, no restart, no firmware command.
//!
//! Without a WINCTRL MCDU, a MOZA MA3F or MB7F shows the same pages (moza.rs).
use crate::hid;
use crate::moza;
use crate::util::Json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

pub const VID: u16 = 0x4098;
/// One MCDU, three names, each its own USB product id (SimAppPro renames it).
pub const PIDS: [(u16, &str); 3] = [(0xBB36, "CAPTAIN"), (0xBB3A, "OBSERVER"), (0xBB3E, "CO-PILOT")];
const PART: u32 = 0xBB32;
pub const COLS: usize = 24;
pub const ROWS: usize = 14;
const REPORT: usize = 64;
/// where the grid sits on the panel's 640x480 surface, and where the font upload puts it (WwDevicesDotnet's numbers)
const ORIGIN: (u16, u16) = (52, 24);
const FONT_ORIGIN: (u16, u16) = (52, 20);
/// a screen sent too soon after the last one can come out garbled
const SCREEN_GAP: Duration = Duration::from_millis(40);
const LOOK_AGAIN_S: f64 = 3.0;
const MOZA_AGAIN_S: f64 = 15.0;
/// a MOZA panel's keys are looked for this often: at first, and after this many times
const KEYS_AGAIN_S: (f64, f64) = (1.0, 30.0);
const KEYS_SOON: u32 = 15;

/// The lamps, by SET_LEDX index.
pub const LED_BACKLIGHT: u8 = 0;
pub const LED_SCREEN: u8 = 1;
pub const LED_MARKERS: u8 = 2;
/// The nine indicators, 8 to 16: FAIL, FM, MCDU, MENU, FM1, IND, RDY, STATUS, FM2. On or off, shown only while the
/// marker light (index 2) is up.
pub const INDICATORS: [(&str, u8); 9] = [
    ("FAIL", 8),
    ("FM", 9),
    ("MCDU", 10),
    ("MENU", 11),
    ("FM1", 12),
    ("IND", 13),
    ("RDY", 14),
    ("STATUS", 15),
    ("FM2", 16),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
// the MCDU's whole palette, whether a page uses a colour or not
#[allow(dead_code)]
pub enum Color {
    Black = 0,
    Amber,
    White,
    Cyan,
    Green,
    Magenta,
    Red,
    Yellow,
    Brown,
    Grey,
    Khaki,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub small: bool,
}

impl Cell {
    pub const BLANK: Cell = Cell { ch: ' ', fg: Color::White, bg: Color::Black, small: false };

    /// The cell's look, as an index into the format table the grid declares: 363 per font, 33 per foreground, 3 per
    /// background, then 1 on the screen's first cell and 2 on its last.
    fn format(&self, first: bool, last: bool) -> u16 {
        let mut code = self.fg as u16 * 33 + self.bg as u16 * 3;
        if self.small {
            code += 363;
        }
        if first {
            code += 1;
        } else if last {
            code += 2;
        }
        code
    }
}

/// A whole screen. The panel can't take a cell on its own: every write is all 336.
#[derive(Clone, PartialEq, Debug)]
pub struct Screen {
    pub cells: Vec<Cell>,
}

impl Default for Screen {
    fn default() -> Self {
        Screen { cells: vec![Cell::BLANK; COLS * ROWS] }
    }
}

impl Screen {
    /// The screen as text, one line per row (for the tests).
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.cells
            .chunks(COLS)
            .map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The screen for the editor's picture of the MCDU: one [text, colors, small] per row. colors has a letter per cell
    /// (the Color's index in "kawcgmrybex"), small a 1 per cell in the small font.
    pub fn for_editor(&self) -> Vec<[String; 3]> {
        const LETTERS: &[u8] = b"kawcgmrybex";
        self.cells
            .chunks(COLS)
            .map(|row| {
                [
                    row.iter().map(|c| c.ch).collect(),
                    row.iter().map(|c| LETTERS.get(c.fg as usize).copied().unwrap_or(b'w') as char).collect(),
                    row.iter().map(|c| if c.small { '1' } else { '0' }).collect(),
                ]
            })
            .collect()
    }

    /// Text from a column; whatever runs past the edge is cut.
    pub fn put(&mut self, row: usize, col: usize, text: &str, fg: Color, small: bool) {
        if row >= ROWS {
            return;
        }
        for (i, ch) in text.chars().enumerate() {
            let c = col + i;
            if c >= COLS {
                break;
            }
            self.cells[row * COLS + c] = Cell { ch: shown(ch), fg, bg: Color::Black, small };
        }
    }

    pub fn left(&mut self, row: usize, text: &str, fg: Color, small: bool) {
        self.put(row, 0, text, fg, small);
    }

    pub fn right(&mut self, row: usize, text: &str, fg: Color, small: bool) {
        let n = text.chars().count().min(COLS);
        let text: String = text.chars().take(COLS).collect();
        self.put(row, COLS - n, &text, fg, small);
    }

    pub fn center(&mut self, row: usize, text: &str, fg: Color, small: bool) {
        let n = text.chars().count().min(COLS);
        let text: String = text.chars().take(COLS).collect();
        self.put(row, (COLS - n) / 2, &text, fg, small);
    }

    /// The reports that paint it: each cell is its format index, low byte first, then its character in UTF-8, and the
    /// stream runs on across 64-byte reports after the 0xf2 report id, the last one zero padded.
    fn reports(&self) -> Vec<[u8; REPORT]> {
        let mut stream = Vec::with_capacity(self.cells.len() * 3);
        let last = self.cells.len().saturating_sub(1);
        for (i, cell) in self.cells.iter().enumerate() {
            stream.extend_from_slice(&cell.format(i == 0, i == last).to_le_bytes());
            let mut utf8 = [0u8; 4];
            stream.extend_from_slice(cell.ch.encode_utf8(&mut utf8).as_bytes());
        }
        stream
            .chunks(REPORT - 1)
            .map(|chunk| {
                let mut r = [0u8; REPORT];
                r[0] = 0xf2;
                r[1..1 + chunk.len()].copy_from_slice(chunk);
                r
            })
            .collect()
    }
}

/// The characters the font has a slot for, in the upload's order. Anything else is shown as a space (lower case is
/// fine: the font has it).
pub const CHARSET: &str =
    " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~°☐←↑→↓Δ⬡◀▶█▲▼■□";

fn shown(ch: char) -> char {
    if CHARSET.contains(ch) {
        ch
    } else {
        match ch {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' | 'ä' => 'a',
            'ô' | 'ö' => 'o',
            'û' | 'ü' | 'ù' => 'u',
            'î' | 'ï' => 'i',
            'ç' => 'c',
            '–' | '—' => '-',
            '’' | '‘' => '\'',
            '“' | '”' => '"',
            '…' => '.',
            '·' | '•' => '.',
            _ => ' ',
        }
    }
}

// ------------------------------------------------------------------------------------------------- the keys

/// The keys' names by button number (1-based: byte 1 + (n-1)/8 of report 1, bit (n-1)%8), WwDevicesDotnet's map.
pub const KEYS: [&str; 74] = [
    "LSK1L", "LSK2L", "LSK3L", "LSK4L", "LSK5L", "LSK6L", "LSK1R", "LSK2R", //
    "LSK3R", "LSK4R", "LSK5R", "LSK6R", "DIR", "PROG", "PERF", "INIT", //
    "DATA", "BLANK1", "BRT", "FPLN", "RADNAV", "FUELPRED", "SECFPLN", "ATCCOMM", //
    "MENU", "DIM", "AIRPORT", "BLANK2", "LEFT", "UP", "RIGHT", "DOWN", //
    "1", "2", "3", "4", "5", "6", "7", "8", //
    "9", ".", "0", "+/-", "A", "B", "C", "D", //
    "E", "F", "G", "H", "I", "J", "K", "L", //
    "M", "N", "O", "P", "Q", "R", "S", "T", //
    "U", "V", "W", "X", "Y", "Z", "/", "SP", //
    "OVFY", "CLR",
];

pub fn key_name(n: u16) -> &'static str {
    KEYS.get((n as usize).wrapping_sub(1)).copied().unwrap_or("?")
}

pub fn key_number(name: &str) -> Option<u16> {
    let want = name.trim().to_uppercase().replace([' ', '_'], "");
    let want = match want.as_str() {
        "MCDUMENU" => "MENU".to_string(),
        "SPACE" => "SP".to_string(),
        "SLASH" => "/".to_string(),
        "DOT" | "DECIMAL" => ".".to_string(),
        "PLUSMINUS" => "+/-".to_string(),
        other => other.to_string(),
    };
    KEYS.iter().position(|k| *k == want).map(|i| i as u16 + 1)
}

/// Which keys are down in a report 1 (bytes 1 to 10 hold the 74 keys; the bytes after them change by themselves).
fn keys_down(report: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    for n in 1..=KEYS.len() as u16 {
        let i = n as usize - 1;
        if report.get(1 + i / 8).map(|b| b & (1 << (i % 8)) != 0).unwrap_or(false) {
            out.push(n);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------- the font

const GLYPH_W: usize = 21;
const GLYPH_H: usize = 31;
/// the row just under the letters, the same for both sizes so they share a line
const BASELINE: i32 = 26;
const LARGE_PX: f32 = 27.0;
const SMALL_PX: f32 = 20.0;

/// One glyph, 31 rows of 3 bytes, the most significant bit leftmost.
fn glyph(ch: char, small: bool) -> Vec<u8> {
    let mut px = vec![false; GLYPH_W * GLYPH_H];
    let mut set = |x: i32, y: i32| {
        if (0..GLYPH_W as i32).contains(&x) && (0..GLYPH_H as i32).contains(&y) {
            px[y as usize * GLYPH_W + x as usize] = true;
        }
    };
    // the box an upper-case letter fills, for the shapes drawn by hand
    let (top, bottom, l, r) = if small { (13, BASELINE - 1, 4, 15) } else { (9, BASELINE - 1, 2, 17) };
    let mid_x = (l + r) / 2;
    let mid_y = (top + bottom) / 2;
    match ch {
        '█' => (top..=bottom).for_each(|y| (l..=r).for_each(|x| set(x, y))),
        '■' => (top + 3..=bottom - 3).for_each(|y| (l + 2..=r - 2).for_each(|x| set(x, y))),
        '□' | '☐' | '⬡' => {
            for y in top + 2..=bottom - 2 {
                for x in l + 1..=r - 1 {
                    if y <= top + 3 || y >= bottom - 3 || x <= l + 2 || x >= r - 2 {
                        set(x, y);
                    }
                }
            }
        }
        '▲' | '▼' => {
            let h = bottom - top;
            for i in 0..=h {
                let y = if ch == '▲' { top + i } else { bottom - i };
                let half = (i * (r - l) / 2) / h.max(1);
                (mid_x - half..=mid_x + half).for_each(|x| set(x, y));
            }
        }
        '◀' | '▶' => {
            let w = r - l;
            for i in 0..=w {
                let x = if ch == '▶' { l + i } else { r - i };
                let half = ((w - i) * (bottom - top) / 2) / w.max(1);
                (mid_y - half..=mid_y + half).for_each(|y| set(x, y));
            }
        }
        ' ' => {}
        _ => {
            let font = crate::render::mono_font();
            if font.lookup_glyph_index(ch) != 0 {
                let (m, cover) = font.rasterize(ch, if small { SMALL_PX } else { LARGE_PX });
                let x0 = ((GLYPH_W as f32 - m.advance_width) / 2.0).round() as i32 + m.xmin;
                let y0 = BASELINE - (m.ymin + m.height as i32);
                for y in 0..m.height {
                    for x in 0..m.width {
                        if cover[y * m.width + x] >= 100 {
                            set(x0 + x as i32, y0 + y as i32);
                        }
                    }
                }
            }
        }
    }
    let per_row = GLYPH_W.div_ceil(8);
    let mut out = vec![0u8; per_row * GLYPH_H];
    for y in 0..GLYPH_H {
        for x in 0..GLYPH_W {
            if px[y * GLYPH_W + x] {
                out[y * per_row + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

/// One step of the font upload.
enum Step {
    Report([u8; REPORT]),
    /// a lamp, by its index: the level sent is the user's, not the one the map recorded
    Led(u8),
}

/// SimAppPro's upload, from WwDevicesDotnet's packet map, with our glyphs, the grid's origin, the glyph size and the
/// screen brightness put in. Every report is checked: screen reports and one SET_LEDX, or nothing is sent at all.
fn font_upload(screen_level: u8) -> Result<Vec<Step>, String> {
    let map: Json =
        serde_json::from_str(include_str!("../assets/mcdu/font-packet-map-3x31.json")).map_err(|e| e.to_string())?;
    let num = |k: &str| map[k].as_i64().unwrap_or(-1);
    let list = |k: &str| map[k].as_array().cloned().unwrap_or_default();
    let prefix = format!("{:02x}{:02x}", PART & 0xff, (PART >> 8) & 0xff);
    let mut blob: Vec<u8> = Vec::new();
    let mut lens = Vec::new();
    for p in list("Packets") {
        let hex: String = p
            .as_str()
            .unwrap_or("")
            .replace("{CP}", &prefix)
            .chars()
            .map(|c| if "_HLWXY".contains(c) { '0' } else { c })
            .collect();
        let start = blob.len();
        for i in (0..hex.len()).step_by(2) {
            blob.push(
                hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or("the packet map isn't hex")?,
            );
        }
        lens.push(blob.len() - start);
    }
    for (key, small) in [("LargeGlyphOffsets", false), ("SmallGlyphOffsets", true)] {
        for slot in list(key) {
            let Some(ch) = slot["Character"].as_str().and_then(|s| s.chars().next()) else { continue };
            let map: Vec<i64> =
                slot["GlyphMap"].as_array().map(|a| a.iter().filter_map(|v| v.as_i64()).collect()).unwrap_or_default();
            let mut at = Vec::new();
            let mut i = 0;
            while i < map.len() {
                if map[i] == -1 && i + 2 < map.len() {
                    at.extend(map[i + 1] as usize..=map[i + 2] as usize);
                    i += 3;
                } else {
                    if map[i] >= 0 {
                        at.push(map[i] as usize);
                    }
                    i += 1;
                }
            }
            let bytes = glyph(ch, small);
            if at.len() != bytes.len() {
                return Err(format!("{ch:?} has room for {} bytes, not {}", at.len(), bytes.len()));
            }
            for (o, b) in at.into_iter().zip(bytes) {
                *blob.get_mut(o).ok_or("a glyph maps past the end")? = b;
            }
        }
    }
    let mut set = |o: i64, v: u8| {
        if let Some(b) = usize::try_from(o).ok().and_then(|o| blob.get_mut(o)) {
            *b = v;
        }
    };
    set(num("XOffsetOffset"), FONT_ORIGIN.0 as u8);
    set(num("YOffsetOffset"), FONT_ORIGIN.1 as u8);
    for o in list("GlyphWidthOffsets") {
        set(o.as_i64().unwrap_or(-1), 23);
    }
    for o in list("GlyphHeightOffsets") {
        set(o.as_i64().unwrap_or(-1), GLYPH_H as u8);
    }
    set(num("DisplayBrightnessOffset"), screen_level);
    let mut steps = Vec::with_capacity(lens.len());
    let mut at = 0;
    for len in lens {
        let r = &blob[at..at + len];
        at += len;
        match r.first() {
            Some(0xf0) if len <= REPORT => {
                let mut rep = [0u8; REPORT];
                rep[..len].copy_from_slice(r);
                steps.push(Step::Report(rep));
            }
            // 02 | part | 03 | 49 index value: a lamp, sent through led_report like every other
            Some(0x02) if len >= 9 && r[5] == 3 && r[6] == 0x49 => steps.push(Step::Led(r[7])),
            _ => {
                return Err(format!(
                    "the packet map has a report that isn't a screen report or a lamp: {:02x?}",
                    &r[..len.min(8)]
                ))
            }
        }
    }
    Ok(steps)
}

// ------------------------------------------------------------------------------------------------- the wire

/// SET_LEDX on report 0x02, padded to the MCDU's 64-byte output report. The only command built here.
fn led_report(index: u8, value: u8) -> [u8; REPORT] {
    let mut r = [0u8; REPORT];
    r[..9].copy_from_slice(&[0x02, (PART & 0xff) as u8, (PART >> 8) as u8, 0, 0, 3, 0x49, index, value]);
    r
}

/// A structured command on the 0xf0 channel: part, function, clock, "answer?" (no), length, payload.
fn structured(function: u32, clock: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(17 + payload.len());
    out.extend_from_slice(&PART.to_le_bytes());
    out.extend_from_slice(&function.to_le_bytes());
    out.extend_from_slice(&clock.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// What a cell can look like: font slot 5 or 6, eleven foregrounds, eleven backgrounds (B G R A), and the first/last
/// cell marker; the panel indexes their product. SimAppPro's own declarations, as WwDevicesDotnet recorded them.
const FEATURES: [&str; 27] = [
    "0100050000000200000000000000",
    "0100060000000300000000000000",
    "0200000000ff0400000000000000",
    "020000a5ffff0500000000000000",
    "0200ffffffff0600000000000000",
    "0200ffff00ff0700000000000000",
    "02003dff00ff0800000000000000",
    "0200ff63ffff0900000000000000",
    "02000000ffff0a00000000000000",
    "020000ffffff0b00000000000000",
    "0200425c61ff0c00000000000000",
    "0200777777ff0d00000000000000",
    "02005e7379ff0e00000000000000",
    "0300000000ff0f00000000000000",
    "030000a5ffff1000000000000000",
    "0300ffffffff1100000000000000",
    "0300ffff00ff1200000000000000",
    "03003dff00ff1300000000000000",
    "0300ff63ffff1400000000000000",
    "03000000ffff1500000000000000",
    "030000ffffff1600000000000000",
    "0300425c61ff1700000000000000",
    "0300777777ff1800000000000000",
    "03005e7379ff1900000000000000",
    "0400000000001a00000000000000",
    "0400010000001b00000000000000",
    "0400020000001c00000000000000",
];

/// Declare the grid: clearFeatureInfo, setScreenInfo, the features, setCompositeIndexBytes, buildFormatTable.
fn grid_table(clock: u32) -> Vec<u8> {
    let mut out = structured(0x11e, clock, &[]);
    let mut info = Vec::new();
    for v in [ORIGIN.0, ORIGIN.1, ROWS as u16, COLS as u16] {
        info.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(structured(0x118, clock, &info));
    for f in FEATURES {
        let bytes: Vec<u8> =
            (0..f.len()).step_by(2).map(|i| u8::from_str_radix(&f[i..i + 2], 16).unwrap_or(0)).collect();
        out.extend(structured(0x119, clock, &bytes));
    }
    out.extend(structured(0x11a, clock, &[2]));
    out.extend(structured(0x11c, clock, &[]));
    out
}

/// A logical frame cut into 0xf0 reports: f0, 00, the host's counter, the length, then up to 60 bytes.
fn pixel_reports(frame: &[u8], seq: &mut u8) -> Vec<[u8; REPORT]> {
    frame
        .chunks(60)
        .map(|chunk| {
            *seq = seq.wrapping_add(1);
            let mut r = [0u8; REPORT];
            r[0] = 0xf0;
            r[2] = *seq;
            r[3] = chunk.len() as u8;
            r[4..4 + chunk.len()].copy_from_slice(chunk);
            r
        })
        .collect()
}

struct Port {
    h: HANDLE,
}

impl Port {
    fn open(path: &str) -> Option<Port> {
        let h = hid::open(path, GENERIC_WRITE)?;
        // the MCDU's output report is 64 bytes; anything else isn't the panel this was written for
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
        if len != REPORT {
            log::warn!("MCDU: its output report is {len} bytes, not {REPORT}, so nothing is sent to it");
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(Port { h })
    }

    fn write(&self, r: &[u8; REPORT]) -> bool {
        // only the screen channels and SET_LEDX ever go out
        let ok_kind = matches!(r[0], 0xf0 | 0xf2) || (r[0] == 0x02 && r[5] == 3 && r[6] == 0x49);
        if !ok_kind {
            log::error!("MCDU: refused to send a report that isn't a screen report or a lamp");
            return false;
        }
        let mut written = 0u32;
        unsafe {
            WriteFile(self.h, r.as_ptr(), REPORT as u32, &mut written, std::ptr::null_mut()) != 0
                && written as usize == REPORT
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}

// ------------------------------------------------------------------------------------------------- the worker

#[derive(Clone, PartialEq)]
struct Lamps {
    backlight: u8,
    screen: u8,
    markers: u8,
    /// indicator index -> on
    on: Vec<u8>,
}

struct St {
    want: Screen,
    lamps: Lamps,
    stop: bool,
    /// set by the key reader when the panel goes away
    gone: bool,
    /// the panel's name while it's connected
    connected: Option<String>,
    /// why a panel that's plugged in can't be used
    problem: Option<String>,
}

pub enum Event {
    Key(u16, bool),
    Attached,
    Detached,
}

pub struct Mcdu {
    st: Arc<(Mutex<St>, Condvar)>,
    rx: Receiver<Event>,
    reading: Arc<AtomicIsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn level(cfg: &Json, key: &str, default: f64) -> u8 {
    let pct = cfg[key].as_f64().unwrap_or(default).clamp(0.0, 100.0);
    (pct * 255.0 / 100.0).round() as u8
}

impl Mcdu {
    pub fn new(cfg: &Json) -> Mcdu {
        let lamps = Lamps {
            backlight: level(cfg, "key_lights", 60.0),
            screen: level(cfg, "brightness", 90.0),
            markers: level(cfg, "indicators", 80.0),
            on: Vec::new(),
        };
        let st = Arc::new((
            Mutex::new(St { want: Screen::default(), lamps, stop: false, gone: false, connected: None, problem: None }),
            Condvar::new(),
        ));
        let (tx, rx) = channel();
        let reading = Arc::new(AtomicIsize::new(0));
        let (st2, reading2) = (st.clone(), reading.clone());
        let thread = std::thread::Builder::new().name("mcdu".into()).spawn(move || work(st2, tx, reading2)).ok();
        Mcdu { st, rx, reading, thread }
    }

    /// Show this screen (sent only if it differs from what's there).
    pub fn show(&self, screen: &Screen) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        if s.want != *screen {
            s.want = screen.clone();
            c.notify_all();
        }
    }

    pub fn set_lamps(&self, backlight: u8, screen: u8, markers: u8, on: &[u8]) {
        let (m, c) = &*self.st;
        let mut s = m.lock().unwrap();
        let mut on = on.to_vec();
        on.sort_unstable();
        let lamps = Lamps { backlight, screen, markers, on };
        if s.lamps != lamps {
            s.lamps = lamps;
            c.notify_all();
        }
    }

    pub fn connected(&self) -> Option<String> {
        self.st.0.lock().unwrap().connected.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.st.0.lock().unwrap().problem.clone()
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Blank the screen and put the indicators out (the panel keeps whatever it was last sent), then stop.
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
            let until = Instant::now() + Duration::from_secs_f64(timeout);
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn find() -> Option<(String, &'static str)> {
    for p in hid::device_paths() {
        let low = p.to_lowercase();
        for (pid, name) in PIDS {
            if low.contains(&format!("vid_{VID:04x}&pid_{pid:04x}")) {
                return Some((p, name));
            }
        }
    }
    None
}

fn send_lamps(port: &Port, lamps: &Lamps) -> bool {
    let mut ok = port.write(&led_report(LED_BACKLIGHT, lamps.backlight))
        && port.write(&led_report(LED_SCREEN, lamps.screen))
        && port.write(&led_report(LED_MARKERS, lamps.markers));
    for (_, i) in INDICATORS {
        ok = ok && port.write(&led_report(i, lamps.on.contains(&i) as u8));
    }
    ok
}

/// Run a MOZA CDU until it's unplugged or the app stops. Err says why it can't be used.
fn run_moza(
    cdu: &moza::Found,
    st: &Arc<(Mutex<St>, Condvar)>,
    tx: &Sender<Event>,
    reading: &Arc<AtomicIsize>,
    kept: &mut BTreeMap<moza::Kind, moza::Before>,
) -> Result<(), String> {
    let port = moza::Port::open(&cdu.port).map_err(|taken| match taken {
        true => "another program is using it. Close MOZA Cockpit",
        false => "its serial port can't be opened",
    })?;
    let mut open_keys = || match moza::keys_of(cdu.kind).as_deref().and_then(hid::Reader::open) {
        Some(reader) => read_moza_keys(cdu.kind, reader, tx.clone(), reading.clone()),
        None => false,
    };
    talk_to_moza(cdu.kind, &port, &crate::util::mono, &mut open_keys, st, tx, reading, kept)
}

/// The same, over any wire and clock. `kept` is what to put back on panels that went before that could be done, and
/// open_keys starts reading the keys, if they're there.
#[allow(clippy::too_many_arguments)]
fn talk_to_moza(
    kind: moza::Kind,
    port: &dyn moza::Wire,
    now: &dyn Fn() -> f64,
    open_keys: &mut dyn FnMut() -> bool,
    st: &Arc<(Mutex<St>, Condvar)>,
    tx: &Sender<Event>,
    reading: &Arc<AtomicIsize>,
    kept: &mut BTreeMap<moza::Kind, moza::Before>,
) -> Result<(), String> {
    let name = kind.name();
    let m = &st.0;
    let mut session = moza::Session::new(now(), kept.remove(&kind).unwrap_or_default());
    let mut on = false;
    let mut put_back = false;
    let (mut looks, mut looked) = (0, f64::NEG_INFINITY);
    let result = loop {
        let (want, lamps, stop) = {
            let s = m.lock().unwrap();
            (s.want.clone(), s.lamps.clone(), s.stop)
        };
        if stop {
            session.stop(now());
        } else {
            session.show(&want);
            session.light(moza::Lights::new(kind, lamps.screen, lamps.backlight, lamps.markers, &lamps.on));
            session.tick(now());
        }
        // waits a moment for something to come, so this goes round 20 times a second at least
        let Some(bytes) = port.write(&session.take()).then(|| port.read()).flatten() else {
            break Ok(()); // unplugged
        };
        session.feed(&bytes, now());
        if session.stopped(now()) {
            port.write(&session.take());
            log::info!("MCDU: the {name} shows its own pages again");
            put_back = true;
            break Ok(());
        }
        if let Some(why) = session.failed() {
            break Err(why.to_string());
        }
        if session.ready() && !on {
            on = true;
            log::info!("MCDU: {name} found, and showing our pages");
            {
                let mut s = m.lock().unwrap();
                s.connected = Some(name.to_string());
                s.problem = None;
            }
            let _ = tx.send(Event::Attached);
        }
        // Windows may have its keys only a while after its port, and they may go and come back by themselves
        let wait = if looks < KEYS_SOON { KEYS_AGAIN_S.0 } else { KEYS_AGAIN_S.1 };
        if on && !stop && reading.load(Ordering::SeqCst) == 0 && now() - looked >= wait {
            looked = now();
            looks += 1;
            if open_keys() {
                log::info!("MCDU: the {name}'s keys are read");
                looks = 0;
            } else if looks == KEYS_SOON {
                log::warn!("MCDU: the {name}'s keys can't be read. They're looked for now and then");
            }
        }
    };
    if !put_back {
        kept.insert(kind, session.before().clone());
    }
    if on {
        log::info!("MCDU: {name} disconnected");
        m.lock().unwrap().connected = None;
        let _ = tx.send(Event::Detached);
        let h = reading.swap(0, Ordering::SeqCst);
        if h != 0 {
            hid::cancel(h as HANDLE);
        }
    }
    result
}

/// Its keys are a game controller's buttons, read on a thread of their own until they're gone.
fn read_moza_keys(kind: moza::Kind, mut reader: hid::Reader, tx: Sender<Event>, reading: Arc<AtomicIsize>) -> bool {
    let raw = reader.handle as isize;
    reading.store(raw, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("mcdu-keys".into())
        .spawn(move || {
            // what's down already isn't a press
            let mut down = reader.current().map(|s| s.0).unwrap_or_default();
            while let Some((now, _)) = reader.read() {
                for (from, to, pressed) in [(&down, &now, true), (&now, &down, false)] {
                    for k in to.iter().filter(|k| !from.contains(k)).filter_map(|k| kind.key(*k)) {
                        let _ = tx.send(Event::Key(k, pressed));
                    }
                }
                down = now;
            }
            // nobody may cancel it once it's closed
            let _ = reading.compare_exchange(raw, 0, Ordering::SeqCst, Ordering::SeqCst);
        })
        .is_ok()
}

fn work(st: Arc<(Mutex<St>, Condvar)>, tx: Sender<Event>, reading: Arc<AtomicIsize>) {
    let started = Instant::now();
    let clock = || started.elapsed().as_millis() as u32;
    let (m, c) = &*st;
    let mut seq = 0u8;
    let mut upload: Option<Vec<Step>> = None;
    let mut looked = f64::NEG_INFINITY;
    // a MOZA panel that couldn't be used is tried again by itself: MOZA Cockpit may have been closed since
    let mut moza_again = f64::INFINITY;
    let mut kept = BTreeMap::new();
    loop {
        if m.lock().unwrap().stop {
            return;
        }
        let look = hid::worth_looking(looked) || crate::util::mono() >= moza_again;
        let found = if look {
            looked = crate::util::mono();
            find()
        } else {
            None
        };
        if found.is_none() && look {
            match moza::find() {
                Some(cdu) => {
                    if let Err(why) = run_moza(&cdu, &st, &tx, &reading, &mut kept) {
                        let mut s = m.lock().unwrap();
                        if s.problem.as_ref() != Some(&why) {
                            log::warn!("MCDU: the {} can't be used: {why}", cdu.kind.name());
                        }
                        s.problem = Some(why);
                    }
                    moza_again = crate::util::mono() + MOZA_AGAIN_S;
                }
                None => {
                    m.lock().unwrap().problem = None;
                    moza_again = f64::INFINITY;
                }
            }
        }
        let Some((path, name)) = found else {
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
        // the keys, on their own handle so a waiting read never holds up a screen
        if let Some(rh) = hid::open(&path, GENERIC_READ) {
            let raw = rh as isize;
            reading.store(raw, Ordering::SeqCst);
            let (tx2, st2, reading2) = (tx.clone(), st.clone(), reading.clone());
            std::thread::Builder::new()
                .name("mcdu-keys".into())
                .spawn(move || {
                    let rh = raw as HANDLE;
                    let mut buf = [0u8; REPORT];
                    let mut down: Vec<u16> = Vec::new();
                    loop {
                        let mut got = 0u32;
                        if unsafe { ReadFile(rh, buf.as_mut_ptr(), REPORT as u32, &mut got, std::ptr::null_mut()) } == 0
                        {
                            break;
                        }
                        if buf[0] != 1 {
                            continue;
                        }
                        let now = keys_down(&buf[..got as usize]);
                        for k in now.iter().filter(|k| !down.contains(k)) {
                            let _ = tx2.send(Event::Key(*k, true));
                        }
                        for k in down.iter().filter(|k| !now.contains(k)) {
                            let _ = tx2.send(Event::Key(*k, false));
                        }
                        down = now;
                    }
                    // nobody may cancel it once it's closed
                    let _ = reading2.compare_exchange(rh as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
                    unsafe { CloseHandle(rh) };
                    let (m, c) = &*st2;
                    m.lock().unwrap().gone = true;
                    c.notify_all();
                })
                .ok();
        }
        let screen_level = m.lock().unwrap().lamps.screen;
        if upload.is_none() {
            match font_upload(screen_level) {
                Ok(u) => upload = Some(u),
                Err(e) => {
                    log::error!("MCDU: can't build the font upload ({e}), so the screen stays as it is");
                    return;
                }
            }
        }
        let t0 = Instant::now();
        let mut ok = true;
        for step in upload.as_ref().unwrap() {
            ok = match step {
                Step::Report(r) => port.write(r),
                Step::Led(i) => port.write(&led_report(*i, screen_level)),
            };
            if !ok {
                break;
            }
        }
        if ok {
            for r in pixel_reports(&grid_table(clock()), &mut seq) {
                ok = ok && port.write(&r);
            }
        }
        if !ok {
            log::info!("MCDU {name}: it went away during the font upload");
            continue;
        }
        log::info!("MCDU {name} found, font sent in {:.1} s ({path})", t0.elapsed().as_secs_f64());
        m.lock().unwrap().connected = Some(name.to_string());
        let _ = tx.send(Event::Attached);
        let mut painted: Option<Screen> = None;
        let mut lit: Option<Lamps> = None;
        let mut last = Instant::now() - SCREEN_GAP;
        loop {
            let (want, lamps, stop, gone) = {
                let s = m.lock().unwrap();
                let s = c
                    .wait_while(s, |s| {
                        !s.stop && !s.gone && Some(&s.want) == painted.as_ref() && Some(&s.lamps) == lit.as_ref()
                    })
                    .unwrap();
                (s.want.clone(), s.lamps.clone(), s.stop, s.gone)
            };
            if stop {
                // the panel keeps what it was last sent, so leave it blank and its indicators out
                let blank = Lamps { on: Vec::new(), ..lamps };
                let _ = Screen::default().reports().iter().all(|r| port.write(r)) && send_lamps(&port, &blank);
                log::info!("MCDU: screen cleared");
                return;
            }
            if gone {
                break;
            }
            let mut ok = true;
            if Some(&lamps) != lit.as_ref() {
                ok = send_lamps(&port, &lamps);
                lit = Some(lamps);
            }
            if ok && Some(&want) != painted.as_ref() {
                let wait = SCREEN_GAP.saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                ok = want.reports().iter().all(|r| port.write(r));
                last = Instant::now();
                painted = Some(want);
            }
            if !ok {
                break;
            }
        }
        log::info!("MCDU {name} disconnected");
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
    use std::cell::{Cell, RefCell};

    /// A made-up MOZA panel on a clock of its own. `at` is called before each read, and says whether it's still there.
    struct Made<'a> {
        panel: RefCell<moza::tests::Panel>,
        now: &'a Cell<f64>,
        at: &'a dyn Fn(f64) -> bool,
    }

    impl moza::Wire for Made<'_> {
        fn read(&self) -> Option<Vec<u8>> {
            self.now.set(self.now.get() + 0.01);
            (self.at)(self.now.get()).then(|| std::mem::take(&mut self.panel.borrow_mut().out))
        }
        fn write(&self, bytes: &[u8]) -> bool {
            self.panel.borrow_mut().feed(bytes);
            true
        }
    }

    /// The panel is unplugged while it has our brightness, and comes back with it: closing still puts its own back.
    /// Its keys aren't there at first, and are found later.
    #[test]
    fn a_moza_panel_gets_its_own_brightness_back_after_being_unplugged() {
        let lamps = Lamps { backlight: 128, screen: 230, markers: 200, on: vec![] };
        let st = St { want: Screen::default(), lamps, stop: false, gone: false, connected: None, problem: None };
        let st = Arc::new((Mutex::new(st), Condvar::new()));
        let (tx, rx) = channel();
        let reading = Arc::new(AtomicIsize::new(0));
        let mut kept = BTreeMap::new();
        let now = Cell::new(0.0);
        let clock = || now.get();
        let kind = moza::Kind::Mb7f;

        let looks = Cell::new(0);
        let mut later = || {
            looks.set(looks.get() + 1);
            if now.get() > 9.0 {
                reading.store(1, Ordering::SeqCst); // (no real handle)
            }
            now.get() > 9.0
        };
        let unplugged = |t: f64| t < 12.0;
        let wire = Made { panel: RefCell::new(moza::tests::Panel::new()), now: &now, at: &unplugged };
        let own = wire.panel.borrow().screen_level();
        assert_eq!(talk_to_moza(kind, &wire, &clock, &mut later, &st, &tx, &reading, &mut kept), Ok(()));
        assert!((4..=6).contains(&looks.get()), "looked for its keys {} times", looks.get());
        assert_eq!(reading.load(Ordering::SeqCst), 0);
        assert_ne!(wire.panel.borrow().screen_level(), own);
        assert!(st.0.lock().unwrap().connected.is_none());

        let closing = |t: f64| {
            st.0.lock().unwrap().stop = t > 24.0;
            true
        };
        let wire = Made { panel: RefCell::new(wire.panel.into_inner().replugged()), now: &now, at: &closing };
        let mut never = || false;
        assert_eq!(talk_to_moza(kind, &wire, &clock, &mut never, &st, &tx, &reading, &mut kept), Ok(()));
        assert_eq!(wire.panel.borrow().screen_level(), own);
        assert!(wire.panel.borrow().lights_as_new());
        assert!(kept.is_empty());
        assert_eq!(rx.try_iter().filter(|e| matches!(e, Event::Attached)).count(), 2);
    }

    #[test]
    fn key_numbers_round_trip() {
        assert_eq!(key_number("LSK1L"), Some(1));
        assert_eq!(key_number("lsk 6r"), Some(12));
        assert_eq!(key_number("MCDU MENU"), Some(25));
        assert_eq!(key_number("CLR"), Some(74));
        assert_eq!(key_name(74), "CLR");
        assert_eq!(key_name(45), "A");
    }

    #[test]
    fn report_bits_are_keys() {
        let mut r = [0u8; 64];
        r[0] = 1;
        r[1] = 0x01; // LSK1L
        r[10] = 0x02; // CLR
        r[20] = 0xff; // bytes past the keys change by themselves
        assert_eq!(keys_down(&r), vec![1, 74]);
    }

    #[test]
    fn a_blank_screen_marks_its_first_and_last_cell() {
        let r = Screen::default().reports();
        // white on black, large: 2 * 33 = 66, +1 on the first cell
        assert_eq!(&r[0][..4], &[0xf2, 67, 0, b' ']);
        assert_eq!(r.len(), (COLS * ROWS * 3).div_ceil(63));
    }

    #[test]
    fn small_text_uses_the_second_font() {
        let mut s = Screen::default();
        s.put(0, 1, "A", Color::Cyan, true);
        assert_eq!(s.cells[1].format(false, false), 3 * 33 + 363);
    }

    #[test]
    fn only_lamps_and_screen_reports_go_out() {
        let r = led_report(1, 200);
        assert_eq!(&r[..9], &[0x02, 0x32, 0xbb, 0, 0, 3, 0x49, 1, 200]);
        let steps = font_upload(200).expect("the upload builds");
        assert_eq!(steps.len(), 604);
        assert!(steps.iter().all(|s| match s {
            Step::Report(r) => r[0] == 0xf0,
            Step::Led(i) => *i == LED_SCREEN,
        }));
    }

    #[test]
    fn text_is_cut_at_the_edge() {
        let mut s = Screen::default();
        s.right(2, "ABCDEFGHIJKLMNOPQRSTUVWXYZ", Color::Green, false);
        assert_eq!(s.text().lines().nth(2).unwrap(), "ABCDEFGHIJKLMNOPQRSTUVWX");
    }
}

#[cfg(test)]
mod glyph_look {
    #[test]
    #[ignore]
    fn print_glyphs() {
        for (ch, small) in [('A', false), ('g', false), ('A', true), ('°', false), ('▶', false), ('7', true)] {
            let g = super::glyph(ch, small);
            println!("{ch:?} small={small}");
            for row in g.chunks(3) {
                let line: String =
                    (0..21).map(|x| if row[x / 8] & (0x80 >> (x % 8)) != 0 { '#' } else { '.' }).collect();
                println!("{line}");
            }
        }
    }
}
