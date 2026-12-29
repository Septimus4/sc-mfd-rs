//! MOZA's CDUs: the MA3F (Airbus MCDU) and the MB7F (Boeing CDU). Their 24x14 character screen, lamps and lights are
//! driven over the USB serial port they bring; their keys are an ordinary game controller. mcdu.rs runs them behind the
//! same interface as the WINCTRL MCDU.
//!
//! **Not tried on a real panel yet.** The protocol is ported from MobiFlight's MobiFlightMoza library (MIT) and its
//! Python port moza-fcd-py (MIT), which was used on a real MB7F. See THIRD-PARTY-NOTICES.md.
//!
//! In layers, the outermost first: a serial frame (7E, length, command, device pair, payload, checksum); the 0x43
//! tunnel to the screen's own board; a small TCP-like stream with ports, which only the panel opens connections on; and
//! on those the settings, the text screen, and a token the panel wants back now and then.
//!
//! Only what allowed() lists ever leaves here: the handshake, those three connections, four settings (the time, the
//! protocol's version, the screen's brightness and what the screen shows), and three light commands. The panel keeps
//! its brightness when it's switched off, so what it had is read first and put back at the end.
//!
//! Session has no clock, thread or port of its own: it's fed bytes and the time, and says what to send.
use crate::hid;
use crate::hw::MOZA;
use crate::mcdu::{self, Color, Screen, COLS, ROWS};
use crate::util;
use std::collections::VecDeque;
use std::io::Write;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::Communication::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

// ------------------------------------------------------------------------------------------------- the panels

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Ma3f,
    Mb7f,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Ma3f => "MOZA MA3F",
            Kind::Mb7f => "MOZA MB7F",
        }
    }

    fn pid(self) -> u16 {
        match self {
            Kind::Ma3f => 0x1305,
            Kind::Mb7f => 0x1306,
        }
    }

    /// Its own keys from button 39 on, by the name of the MCDU key that does the same. The MB7F has a Boeing's keys, so
    /// each is given the nearest one; EXEC goes to the next page, as DOWN does.
    fn own_keys(self) -> &'static [(u16, &'static str)] {
        match self {
            Kind::Ma3f => &[
                (39, "/"),
                (40, "SP"),
                (41, "OVFY"),
                (57, "DIR"),
                (58, "PROG"),
                (59, "PERF"),
                (60, "INIT"),
                (61, "DATA"),
                (62, "FPLN"),
                (63, "RADNAV"),
                (64, "FUELPRED"),
                (65, "SECFPLN"),
                (66, "ATCCOMM"),
                (67, "MENU"),
                (68, "AIRPORT"),
                (69, "LEFT"),
                (70, "UP"),
                (71, "RIGHT"),
                (72, "DOWN"),
                (73, "BLANK2"),
                (74, "BLANK1"),
            ],
            // MobiFlight has 39, 40 and 41 as /, SP and DEL; moza-fcd-py found this order on a real one
            Kind::Mb7f => &[
                (39, "SP"),
                (40, "OVFY"),
                (41, "/"),
                (57, "INIT"),
                (58, "FPLN"),
                (59, "PERF"),
                (60, "SECFPLN"),
                (61, "FUELPRED"),
                (62, "MENU"),
                (63, "DIR"),
                (64, "AIRPORT"),
                (65, "ATCCOMM"),
                (66, "PROG"),
                (67, "DATA"),
                (68, "RADNAV"),
                (69, "LEFT"),
                (70, "RIGHT"),
                (71, "DOWN"),
            ],
        }
    }

    /// The MCDU key (mcdu::KEYS, 1-based) that one of its buttons is.
    pub fn key(self, button: u16) -> Option<u16> {
        let name = match button {
            1..=9 => char::from(b'0' + button as u8).to_string(),
            10 => ".".into(),
            11 => "0".into(),
            12 => "+/-".into(),
            13..=38 => char::from(b'A' + (button - 13) as u8).to_string(),
            42 => "CLR".into(),
            43..=48 => format!("LSK{}L", button - 42),
            49..=54 => format!("LSK{}R", button - 48),
            55 => "BRT".into(),
            56 => "DIM".into(),
            _ => self.own_keys().iter().find(|(b, _)| *b == button)?.1.into(),
        };
        mcdu::key_number(&name)
    }

    /// The lamp that shows one of the MCDU's indicators (mcdu::INDICATORS). The MB7F's EXEC is for quantum travel and
    /// its MSG for a waypoint.
    fn lamp(self, indicator: u8) -> Option<u8> {
        let name = mcdu::INDICATORS.iter().find(|(_, i)| *i == indicator)?.0;
        let lamps: &[(&str, u8)] = match self {
            Kind::Ma3f => &[
                ("FM1", 0),
                ("IND", 1),
                ("RDY", 2),
                ("STATUS", 3),
                ("FM2", 4),
                ("FAIL", 5),
                ("FM", 6),
                ("MCDU", 7),
                ("MENU", 7),
            ],
            Kind::Mb7f => &[("FAIL", 1), ("IND", 2), ("FM", 3)],
        };
        lamps.iter().find(|(n, _)| *n == name).map(|(_, l)| *l)
    }
}

/// A panel that's plugged in, and its serial port (a Windows device path).
#[derive(Clone, Debug)]
pub struct Found {
    pub kind: Kind,
    pub port: String,
}

/// Serial ports, as Windows lists them.
const SERIAL_PORTS: GUID = GUID::from_u128(0x86e0d1e0_8089_11d0_9ce4_08003e301f73);

pub fn find() -> Option<Found> {
    // looking at the serial ports first: with none of MOZA's there's nothing more to ask
    let ports = hid::interface_paths(SERIAL_PORTS);
    let (kind, port) = [Kind::Ma3f, Kind::Mb7f].into_iter().find_map(|k| {
        let id = format!("vid_{MOZA:04x}&pid_{:04x}", k.pid());
        ports.iter().find(|p| p.to_lowercase().contains(&id)).map(|p| (k, p.clone()))
    })?;
    Some(Found { kind, port })
}

/// Its keys, once Windows has them: that can be a while after its port.
pub fn keys_of(kind: Kind) -> Option<String> {
    hid::controllers().into_iter().find(|c| (c.vid, c.pid) == (MOZA, kind.pid())).map(|c| c.path)
}

// ------------------------------------------------------------------------------------------------- serial frames

const START: u8 = 0x7E;
const SEED: u32 = 0x0D + 0x7E;
const MOST: usize = 64;
const TO_PANEL: u8 = 0x12;
const FROM_PANEL: u8 = 0x21;
const HELLO: u8 = 0x00;
const TUNNEL: u8 = 0x43;
/// reading and setting the lights
const ASK: u8 = 0x44;
const SET: u8 = 0x45;
const MODE: u8 = 0x51;
const RANGE: u8 = 0x52;
const LED: u8 = 0x62;
/// the lights' groups: the keys' and the lamps'
const KEYS: u8 = 1;
const LAMPS: u8 = 3;
/// their brightness goes from 0 to this
const RANGE_TOP: u8 = 15;
const STREAM: u8 = 0x7C;
const REPLY: u8 = 0x80;

/// The whole list of what may be sent. A light command only ever sets a group's mode or brightness, or one lamp.
fn allowed(command: u8, payload: &[u8]) -> bool {
    let group = |g: u8| g == KEYS || g == LAMPS;
    match (command, payload) {
        (HELLO, []) => true,
        (TUNNEL, [HELLO]) => true,
        (TUNNEL, [c, ..]) => c & !REPLY == STREAM,
        (ASK, [MODE | RANGE, g] | [RANGE, g, 0]) => group(*g),
        (SET, [MODE, g, 0..=2]) => group(*g),
        (SET, [RANGE, g, level]) => group(*g) && *level <= RANGE_TOP,
        (SET, [LED, lamp, 0 | 1]) => *lamp < 8,
        _ => false,
    }
}

/// A frame as it goes over the wire. A 7E inside it is sent twice, and counted twice.
fn frame(command: u8, pair: u8, payload: &[u8]) -> Vec<u8> {
    debug_assert!(payload.len() <= MOST);
    let mut out = vec![START];
    let mut sum = SEED;
    let mut put = |b: u8, count: bool| {
        for _ in 0..if b == START { 2 } else { 1 } {
            out.push(b);
            if count {
                sum += b as u32;
            }
        }
        sum as u8
    };
    let mut total = 0;
    for b in [payload.len() as u8, command, pair].iter().chain(payload) {
        total = put(*b, true);
    }
    put(total, false);
    out
}

#[derive(Debug, PartialEq, Clone)]
struct Message {
    command: u8,
    pair: u8,
    payload: Vec<u8>,
}

/// Bytes in, messages out. Anything that isn't a whole, right frame is skipped.
#[derive(Default)]
struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    fn feed(&mut self, data: &[u8]) -> Vec<Message> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(start) = self.buf[at..].iter().position(|b| *b == START).map(|i| at + i) {
            at = start;
            match Self::one(&self.buf[start..]) {
                Some(Ok((m, used))) => {
                    out.push(m);
                    at += used;
                }
                Some(Err(skip)) => at += skip,
                None => {
                    self.buf.drain(..at);
                    return out;
                }
            }
        }
        self.buf.clear();
        out
    }

    /// The frame that starts here and how long it is, or how much to skip; None if there's more to come.
    fn one(b: &[u8]) -> Option<Result<(Message, usize), usize>> {
        let mut body = Vec::with_capacity(MOST + 4);
        let mut i = 1;
        while body.is_empty() || body.len() < body[0] as usize + 4 {
            let c = *b.get(i)?;
            if c == START {
                if *b.get(i + 1)? != START {
                    return Some(Err(i)); // another frame starts here, so this one was cut short
                }
                i += 1;
            }
            body.push(c);
            i += 1;
            if body[0] as usize > MOST {
                return Some(Err(1));
            }
        }
        let n = body.len() - 1;
        let sum: u32 = SEED + body[..n].iter().map(|c| *c as u32 * if *c == START { 2 } else { 1 }).sum::<u32>();
        if body[n] != sum as u8 {
            return Some(Err(1));
        }
        Some(Ok((Message { command: body[1], pair: body[2], payload: body[3..n].to_vec() }, i)))
    }
}

// ------------------------------------------------------------------------------------------------- the stream

const FIN: u8 = 0x00;
const DATA: u8 = 0x01;
const SYN1: u8 = 0x80;
const SYN2: u8 = 0x81;
/// a chunk of data, with what goes around it, just fits in a frame
const CHUNK: usize = 53;
const VERSION: u8 = 2;
const RESEND_S: f64 = 0.6;
const TRIES: u32 = 8;
const STILL_HERE_S: f64 = 3.0;

const TOKENS: u16 = 9010;
const SETTINGS: u16 = 9020;
const FILES: u16 = 9030;
const TEXT: u16 = 9050;
const TEXT_UDP: u16 = 9051;
/// the ones the panel may connect to (never the one for files)
const OURS: [u16; 3] = [TOKENS, SETTINGS, TEXT];

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn syn(to: u16, kind: u8, isn: u16, port: u16, version: u8) -> Vec<u8> {
    [&to.to_be_bytes()[..], &[kind], &isn.to_le_bytes(), &port.to_le_bytes(), &[!version, version]].concat()
}

fn ack(to: u16, isn: u16) -> Vec<u8> {
    [to.to_be_bytes(), isn.to_le_bytes()].concat()
}

fn data(to: u16, isn: u16, bytes: &[u8]) -> Vec<u8> {
    [&to.to_be_bytes()[..], &[DATA], &isn.to_le_bytes(), bytes, &crc(bytes).to_le_bytes()].concat()
}

fn fin(to: u16, isn: u16) -> Vec<u8> {
    [&to.to_be_bytes()[..], &[FIN], &isn.to_le_bytes()].concat()
}

#[derive(Debug, PartialEq)]
enum Request<'a> {
    Open { port: u16, version: u8 },
    Data(&'a [u8]),
    Close,
}

/// (the port it's for, its number, what it is), or None if it isn't right.
fn request(b: &[u8]) -> Option<(u16, u16, Request<'_>)> {
    let to = u16::from_be_bytes([*b.first()?, *b.get(1)?]);
    let isn = u16_at(b, 3)?;
    let what = match (b[2], &b[5..]) {
        (SYN1, [_, _, not, version]) if *not == !version => Request::Open { port: u16_at(b, 5)?, version: *version },
        (DATA, rest) if rest.len() >= 4 => {
            let (bytes, sum) = rest.split_at(rest.len() - 4);
            if u32_at(sum, 0)? != crc(bytes) {
                return None;
            }
            Request::Data(bytes)
        }
        (FIN, []) => Request::Close,
        _ => return None,
    };
    Some((to, isn, what))
}

/// What's been sent and not answered yet.
struct Waiting {
    isn: u16,
    fin: bool,
    wire: Vec<u8>,
    at: f64,
    tries: u32,
}

/// One connection. It sends one thing at a time, and waits for the answer.
struct Connection {
    service: u16,
    local: u16,
    peer: u16,
    peer_isn: u16,
    isn: u16,
    open: bool,
    peer_closed: bool,
    closed: bool,
    waiting: Option<Waiting>,
    heard: f64,
    queue: VecDeque<Vec<u8>>,
}

impl Connection {
    fn idle(&self) -> bool {
        self.waiting.is_none() && self.queue.is_empty()
    }

    fn queue(&mut self, bytes: &[u8]) {
        self.queue.extend(bytes.chunks(CHUNK).map(|c| c.to_vec()));
    }

    fn wait(&mut self, isn: u16, fin: bool, wire: Vec<u8>, now: f64) -> Vec<u8> {
        self.waiting = Some(Waiting { isn, fin, wire: wire.clone(), at: now, tries: 0 });
        wire
    }

    fn next(&mut self) -> u16 {
        let isn = self.isn;
        self.isn = isn.wrapping_add(1);
        isn
    }

    /// What to send now, if anything. Err once the panel has stopped answering.
    fn tick(&mut self, now: f64, closing: bool) -> Result<Option<Vec<u8>>, ()> {
        if let Some(w) = &mut self.waiting {
            if now - w.at < RESEND_S {
                return Ok(None);
            }
            if w.tries >= TRIES {
                return Err(());
            }
            w.tries += 1;
            w.at = now;
            return Ok(Some(w.wire.clone()));
        }
        if !self.open || self.closed {
            return Ok(None);
        }
        if closing || self.peer_closed {
            if !self.peer_closed {
                if let Some(bytes) = self.queue.pop_front() {
                    let isn = self.next();
                    return Ok(Some(self.wait(isn, false, data(self.peer, isn, &bytes), now)));
                }
            }
            let isn = self.next();
            return Ok(Some(self.wait(isn, true, fin(self.peer, isn), now)));
        }
        // nothing to say for a while: an empty one says that we're still here
        let bytes = match self.queue.pop_front() {
            Some(b) => b,
            None if now - self.heard >= STILL_HERE_S => Vec::new(),
            None => return Ok(None),
        };
        let isn = self.next();
        Ok(Some(self.wait(isn, false, data(self.peer, isn, &bytes), now)))
    }
}

// ------------------------------------------------------------------------------------------------- on the connections

const SCREEN_LEVEL: u32 = 0x01;
const TIME: u32 = 0x02;
const PROTOCOL: u32 = 0x07;
const SHOWS: u32 = 0x18;
/// what SHOWS can be: the panel's own pages, or ours
const OWN_PAGES: u8 = 0;
const OUR_PAGES: u8 = 1;
/// the panel says what its settings are in the first seconds
const SETTINGS_S: f64 = 4.0;
const PREAMBLE: [u8; 6] = [7, 1, 0, 0, 0, 0];

const TOKEN: u8 = 0x06;
const WHOLE: u8 = 0x30;
const CHANGES: u8 = 0x31;
const GRID: u8 = 0x32;
const READY: u8 = 0x33;
/// The panel is told to expect the whole screen this often, so it gets it.
const WHOLE_MS: u16 = 750;
/// nothing the panel says in one go is near this long
const TOO_MUCH: usize = 64 * 1024;

fn setting(id: u32, value: &[u8]) -> Vec<u8> {
    debug_assert!(matches!(id, SCREEN_LEVEL | TIME | PROTOCOL | SHOWS));
    let body = [&id.to_le_bytes()[..], value].concat();
    [&[0xFF][..], &(body.len() as u32).to_le_bytes(), &crc(&body).to_le_bytes(), &body].concat()
}

/// The screen's brightness (percent) among the settings the panel sends: the first ones have no frame around them, and
/// start with this one.
fn screen_level(b: &[u8]) -> Option<u32> {
    let mut level = if b.first() == Some(&1) { u32_at(b, 1) } else { None }.filter(|v| (1..=100).contains(v));
    let mut i = 0;
    while let Some(at) = b.get(i..).and_then(|r| r.iter().position(|c| *c == 0xFF)) {
        i += at;
        let body = u32_at(b, i + 1).and_then(|n| b.get(i + 9..(i + 9).checked_add(n as usize)?));
        match body.filter(|body| u32_at(b, i + 5) == Some(crc(body))) {
            Some(body) => {
                if u32_at(body, 0) == Some(SCREEN_LEVEL) {
                    level = u32_at(body, 4).filter(|v| *v <= 100).or(level);
                }
                i += 9 + body.len();
            }
            None => i += 1,
        }
    }
    level
}

fn package(id: u8, payload: &[u8]) -> Vec<u8> {
    [&[id][..], &(payload.len() as u32).to_le_bytes(), payload].concat()
}

/// Take the first whole package off the front.
fn take_package(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let n = u32_at(buf, 1)? as usize;
    if n > TOO_MUCH {
        buf.clear();
        return None;
    }
    if buf.len() < 5 + n {
        return None;
    }
    let payload = buf[5..5 + n].to_vec();
    let id = buf[0];
    buf.drain(..5 + n);
    Some((id, payload))
}

fn grid() -> Vec<u8> {
    let mut p = vec![VERSION];
    for v in [ROWS as u16, COLS as u16, 2] {
        p.extend(v.to_le_bytes());
    }
    p.push(0);
    p.extend(TEXT_UDP.to_le_bytes());
    p.extend(WHOLE_MS.to_le_bytes());
    package(GRID, &p)
}

/// A cell's colour and size. Its colours can be changed in MOZA Cockpit; these are the usual ones. Grey is sent as
/// white, because older panel software shows it black.
fn style(cell: &mcdu::Cell) -> u8 {
    let color = match cell.fg {
        Color::Black => 0,
        Color::Cyan => 1,
        Color::Red => 2,
        Color::Yellow => 3,
        Color::Green => 4,
        Color::Magenta => 5,
        Color::Amber | Color::Brown | Color::Khaki => 6,
        Color::White | Color::Grey => 7,
    };
    color | if cell.small { 0 } else { 0x80 }
}

/// A character in the panel's own font. A control character would stop its row.
fn letter(ch: char) -> char {
    match ch {
        '☐' | '⬡' => '□',
        c if c.is_control() => ' ',
        c => c,
    }
}

/// These rows of the screen: their text, then their styles, packed smaller if that helps.
fn picture(id: u8, sequence: u32, screen: &Screen, rows: &[usize]) -> Vec<u8> {
    let of = |r: usize| &screen.cells[r * COLS..(r + 1) * COLS];
    let mut body = vec![rows.len() as u8];
    for r in rows {
        let text: String = of(*r).iter().map(|c| letter(c.ch)).collect();
        body.extend([*r as u8, 1, 0, COLS as u8]);
        body.extend((text.len() as u16).to_le_bytes());
        body.extend(text.as_bytes());
    }
    body.push(rows.len() as u8);
    for r in rows {
        body.extend([*r as u8, 1, 0, COLS as u8]);
        body.extend(of(*r).iter().map(style));
    }
    package(id, &packed(sequence, 0x03, &body))
}

fn packed(sequence: u32, flags: u8, body: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let small = z.write_all(body).and_then(|_| z.finish()).ok().filter(|s| s.len() < body.len());
    let mut out = vec![VERSION];
    out.extend(sequence.to_le_bytes());
    match small {
        Some(small) => {
            out.push(flags | 0x08);
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(small);
        }
        None => {
            out.push(flags);
            out.extend(body);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------- the session

/// The levels of the lights, and which lamps are lit.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Lights {
    /// percent
    pub screen: u32,
    /// 0 to 15
    pub keys: u8,
    pub lamps: u8,
    /// a bit for each lamp
    pub lit: u8,
}

impl Lights {
    /// From the MCDU's: levels from 0 to 255, and the indicators that are on.
    pub fn new(kind: Kind, screen: u8, keys: u8, lamps: u8, on: &[u8]) -> Lights {
        let level = |v: u8| (v as f64 * RANGE_TOP as f64 / 255.0).round() as u8;
        Lights {
            screen: (screen as f64 / 2.55).round() as u32,
            keys: level(keys),
            lamps: level(lamps),
            lit: on.iter().filter_map(|i| kind.lamp(*i)).fold(0, |all, l| all | 1 << l),
        }
    }
}

/// The brightness and lights a panel had before we changed them. It keeps ours when it's unplugged or the PC sleeps, so
/// this has to outlive the session: once something was changed, what the panel says no longer counts.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Before {
    screen: Option<u32>,
    /// (what, group, value)
    lights: Vec<(u8, u8, u8)>,
    changed: bool,
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum State {
    /// waiting for the answer to the first hello, then to the screen's own
    Hello,
    ScreenHello,
    Running,
}

const HELLO_AGAIN_S: f64 = 1.0;
/// how long it may take to get going, and to say goodbye
const START_S: f64 = 20.0;
const STOP_S: f64 = 2.5;

pub struct Session {
    out: Vec<u8>,
    decoder: Decoder,
    state: State,
    started: f64,
    asked: f64,
    connections: Vec<Connection>,
    failed: Option<&'static str>,
    ready: bool,
    stop_by: Option<f64>,
    // the settings connection: what it has said, and when that's enough
    said: Vec<u8>,
    settings_at: Option<f64>,
    settings_known: bool,
    // the tokens
    tokens: Vec<u8>,
    first_token: bool,
    // the text
    text: Vec<u8>,
    may_draw: bool,
    sequence: u32,
    want: Screen,
    shown: Option<Screen>,
    whole_at: f64,
    // the lights: what's wanted, what was sent, and what the panel had before
    lights: Option<Lights>,
    sent: Option<Lights>,
    before: Before,
}

impl Session {
    pub fn new(now: f64, before: Before) -> Session {
        let mut s = Session {
            out: Vec::new(),
            decoder: Decoder::default(),
            state: State::Hello,
            started: now,
            asked: now,
            connections: Vec::new(),
            failed: None,
            ready: false,
            stop_by: None,
            said: Vec::new(),
            settings_at: None,
            settings_known: false,
            tokens: Vec::new(),
            first_token: true,
            text: Vec::new(),
            may_draw: false,
            sequence: 0,
            want: Screen::default(),
            shown: None,
            whole_at: now,
            lights: None,
            sent: None,
            before,
        };
        s.send(HELLO, &[]);
        s
    }

    /// What to write to the port.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    /// The panel is showing our pages.
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// What to put back, for the next session if this one ends without doing it.
    pub fn before(&self) -> &Before {
        &self.before
    }

    /// Why it can't go on.
    pub fn failed(&self) -> Option<&'static str> {
        self.failed
    }

    pub fn show(&mut self, screen: &Screen) {
        if self.want != *screen {
            self.want = screen.clone();
        }
    }

    pub fn light(&mut self, lights: Lights) {
        self.lights = Some(lights);
    }

    /// Put the panel back as it was, and close the connections.
    pub fn stop(&mut self, now: f64) {
        if self.stop_by.is_some() {
            return;
        }
        self.stop_by = Some(now + STOP_S);
        if !self.ready {
            return;
        }
        if let Some(sent) = self.sent.take() {
            for lamp in (0..8).filter(|l| sent.lit & 1 << l != 0) {
                self.send(SET, &[LED, lamp, 0]);
            }
            if let Some(v) = self.before.screen {
                self.set(SCREEN_LEVEL, &v.to_le_bytes());
            }
            // the brightness first: the mode decides whether it counts
            let mut had = std::mem::take(&mut self.before.lights);
            had.sort_by_key(|h| std::cmp::Reverse(h.0));
            for (what, group, value) in had {
                self.send(SET, &[what, group, value]);
            }
        }
        if let Some(c) = self.connection(TEXT) {
            c.queue.clear();
        }
        self.set(SHOWS, &[OWN_PAGES]);
    }

    pub fn stopped(&self, now: f64) -> bool {
        self.stop_by.is_some_and(|by| now >= by || self.connections.is_empty())
    }

    pub fn feed(&mut self, bytes: &[u8], now: f64) {
        for m in self.decoder.feed(bytes) {
            // the panel also logs to this port, and may still be talking to the program before this one
            if m.pair != FROM_PANEL {
                continue;
            }
            match self.state {
                State::Hello => {
                    if m.command == HELLO | REPLY {
                        self.state = State::ScreenHello;
                        self.asked = now;
                        self.send(TUNNEL, &[HELLO]);
                    }
                    continue;
                }
                State::ScreenHello => {
                    if m.command & !REPLY != TUNNEL {
                        continue;
                    }
                    self.state = State::Running;
                    for (what, group) in [(MODE, KEYS), (MODE, LAMPS), (RANGE, KEYS), (RANGE, LAMPS)] {
                        // reading the keys' brightness takes one byte more
                        let more: &[u8] = if (what, group) == (RANGE, KEYS) { &[0] } else { &[] };
                        self.send(ASK, &[&[what, group], more].concat());
                    }
                }
                State::Running => {}
            }
            self.heard(&m, now);
        }
        self.tick(now);
    }

    fn heard(&mut self, m: &Message, now: f64) {
        if m.command == ASK | REPLY {
            if let [what @ (MODE | RANGE), group @ (KEYS | LAMPS), .., value] = m.payload[..] {
                // only what it had before we changed it
                let had = &mut self.before.lights;
                if !self.before.changed && m.payload.len() >= 3 && !had.iter().any(|h| (h.0, h.1) == (what, group)) {
                    had.push((what, group, value));
                }
            }
            return;
        }
        let Some((c, payload)) = m.payload.split_first() else { return };
        if m.command & !REPLY != TUNNEL || c & !REPLY != STREAM {
            return;
        }
        if c & REPLY != 0 {
            if let [a, b, rest @ ..] = payload {
                if let Some(isn) = u16_at(rest, 0) {
                    self.answered(u16::from_be_bytes([*a, *b]), isn, now);
                }
            }
            return;
        }
        match request(payload) {
            Some((service, isn, Request::Open { port, version })) => self.open(service, isn, port, version, now),
            Some((local, isn, what)) => self.asked_for(local, isn, what, now),
            None => {}
        }
    }

    /// Call often: it sends what's waiting to go.
    pub fn tick(&mut self, now: f64) {
        if self.failed.is_some() {
            return;
        }
        if !self.ready && self.stop_by.is_none() && now - self.started > START_S {
            self.failed = Some(if self.state == State::Hello { "it doesn't answer" } else { "it didn't get ready" });
            return;
        }
        if self.state != State::Running {
            if now - self.asked >= HELLO_AGAIN_S {
                self.asked = now;
                let hello: &[u8] = if self.state == State::Hello { &[] } else { &[HELLO] };
                self.send(if self.state == State::Hello { HELLO } else { TUNNEL }, hello);
            }
            return;
        }
        if self.stop_by.is_none() {
            self.get_ready(now);
            self.draw(now);
            self.send_lights();
        }
        for i in (0..self.connections.len()).rev() {
            let closing = self.stop_by.is_some();
            match self.connections[i].tick(now, closing) {
                Ok(Some(wire)) => self.stream(&wire, false),
                Ok(None) => {}
                Err(()) => {
                    self.connections.remove(i);
                    if !closing {
                        self.failed = Some("it stopped answering");
                    }
                }
            }
        }
    }

    fn get_ready(&mut self, now: f64) {
        if self.settings_at.is_some_and(|t| now >= t) {
            self.settings_at = None;
            self.settings_known = true;
            if !self.before.changed {
                self.before.screen = self.before.screen.or(screen_level(&self.said));
            }
            self.said = Vec::new();
        }
        if !self.ready && self.settings_known && self.may_draw {
            self.ready = true;
            // it may still be at ours from a program that didn't say goodbye, and the same again changes nothing
            self.set(SHOWS, &[OWN_PAGES]);
            self.set(SHOWS, &[OUR_PAGES]);
        }
    }

    fn draw(&mut self, now: f64) {
        if !self.may_draw || !self.connection(TEXT).is_some_and(|c| c.open && c.idle()) {
            return;
        }
        let whole = self.shown.is_none() || now - self.whole_at >= WHOLE_MS as f64 / 1000.0;
        let rows: Vec<usize> = match &self.shown {
            Some(s) if !whole => (0..ROWS)
                .filter(|r| s.cells[r * COLS..(r + 1) * COLS] != self.want.cells[r * COLS..(r + 1) * COLS])
                .collect(),
            _ => (0..ROWS).collect(),
        };
        if rows.is_empty() {
            return;
        }
        if whole {
            self.whole_at = now;
        }
        self.sequence += 1;
        let bytes = picture(if whole { WHOLE } else { CHANGES }, self.sequence, &self.want, &rows);
        self.shown = Some(self.want.clone());
        if let Some(c) = self.connection(TEXT) {
            c.queue(&bytes);
        }
    }

    fn send_lights(&mut self) {
        let Some(want) = self.lights.filter(|l| self.ready && Some(*l) != self.sent) else { return };
        self.before.changed = true;
        let was = self.sent;
        if was.map(|w| w.screen) != Some(want.screen) {
            self.set(SCREEN_LEVEL, &want.screen.min(100).to_le_bytes());
        }
        for (group, level, before) in
            [(KEYS, want.keys, was.map(|w| w.keys)), (LAMPS, want.lamps, was.map(|w| w.lamps))]
        {
            if before.is_none() {
                self.send(SET, &[MODE, group, 0]);
            }
            if before != Some(level) {
                self.send(SET, &[RANGE, group, level]);
            }
        }
        for lamp in 0..8 {
            let on = want.lit >> lamp & 1;
            // at first only the lit ones: which lamps this panel has isn't asked
            if on != was.map_or(0, |w| w.lit >> lamp & 1) {
                self.send(SET, &[LED, lamp, on]);
            }
        }
        self.sent = Some(want);
    }

    // ---- the stream's connections ----

    fn connection(&mut self, service: u16) -> Option<&mut Connection> {
        self.connections.iter_mut().find(|c| c.service == service)
    }

    fn set(&mut self, id: u32, value: &[u8]) {
        let bytes = setting(id, value);
        if let Some(c) = self.connection(SETTINGS) {
            c.queue(&bytes);
        }
    }

    fn send(&mut self, command: u8, payload: &[u8]) {
        if !allowed(command, payload) {
            log::error!("MOZA: refused to send command {command:#04x} {payload:02x?}: it isn't one this app uses");
            return;
        }
        self.out.extend(frame(command, TO_PANEL, payload));
    }

    fn stream(&mut self, wire: &[u8], reply: bool) {
        self.send(TUNNEL, &[&[STREAM | if reply { REPLY } else { 0 }], wire].concat());
    }

    fn open(&mut self, service: u16, isn: u16, peer: u16, version: u8, now: f64) {
        if self.stop_by.is_some() || !OURS.contains(&service) {
            return;
        }
        if let Some(c) = self.connection(service) {
            if !c.open && c.peer == peer {
                // it didn't hear the answer: send it again straight away
                if let Some(wire) = c.waiting.as_mut().map(|w| {
                    w.at = now;
                    w.wire.clone()
                }) {
                    self.stream(&wire, false);
                }
                return;
            }
            // the panel is starting over
            self.connections.retain(|c| c.service != service);
        }
        self.forget(service, now);
        let taken = |p: u16, all: &[Connection]| {
            OURS.contains(&p) || [FILES, TEXT_UDP].contains(&p) || all.iter().any(|c| c.local == p)
        };
        let mut local = peer;
        while taken(local, &self.connections) {
            local = local.wrapping_add(1);
        }
        let mut c = Connection {
            service,
            local,
            peer,
            peer_isn: isn,
            isn: local.wrapping_add(1),
            open: false,
            peer_closed: false,
            closed: false,
            waiting: None,
            heard: now,
            queue: VecDeque::new(),
        };
        let wire = c.wait(local, false, syn(peer, SYN2, local, local, version.min(VERSION)), now);
        self.connections.push(c);
        self.stream(&wire, false);
    }

    /// This connection is new, or gone: what was said on it no longer counts.
    fn forget(&mut self, service: u16, now: f64) {
        match service {
            SETTINGS => {
                (self.said, self.settings_at, self.settings_known) = (Vec::new(), None, false);
                self.not_ready(now);
            }
            TEXT => {
                (self.text, self.may_draw, self.shown) = (Vec::new(), false, None);
                self.not_ready(now);
            }
            _ => (self.tokens, self.first_token) = (Vec::new(), true),
        }
    }

    /// Connections that both sides have closed go. Unless we're stopping, the panel has START_S to open them again.
    fn drop_closed(&mut self, now: f64) {
        while let Some(i) = self.connections.iter().position(|c| c.closed && c.peer_closed) {
            let service = self.connections.remove(i).service;
            if self.stop_by.is_none() {
                self.forget(service, now);
            }
        }
    }

    fn not_ready(&mut self, now: f64) {
        self.ready = false;
        self.sent = None;
        self.started = now;
    }

    fn answered(&mut self, local: u16, isn: u16, now: f64) {
        let Some(c) = self.connections.iter_mut().find(|c| c.local == local) else { return };
        let Some(w) = c.waiting.take_if(|w| w.isn == isn) else { return };
        c.heard = now;
        if !c.open {
            c.open = true;
            if c.service == TEXT {
                c.queue(&grid());
            }
        } else if w.fin {
            c.closed = true;
        }
        self.drop_closed(now);
    }

    fn asked_for(&mut self, local: u16, isn: u16, what: Request, now: f64) {
        let Some(c) = self.connections.iter_mut().find(|c| c.local == local) else { return };
        let new = isn == c.peer_isn.wrapping_add(1);
        if new {
            c.peer_isn = isn;
            c.heard = now;
            c.peer_closed |= what == Request::Close;
        }
        // one it has sent before is answered again, but not used again
        let (wire, service) = (ack(c.peer, c.peer_isn), c.service);
        self.stream(&wire, true);
        self.drop_closed(now);
        if let (true, Request::Data(bytes)) = (new, what) {
            match service {
                SETTINGS => self.settings_said(bytes, now),
                TEXT => self.text_said(bytes),
                _ => self.token_said(bytes),
            }
        }
    }

    // ---- what the panel says on them ----

    fn settings_said(&mut self, bytes: &[u8], now: f64) {
        if self.settings_known || self.said.len() > TOO_MUCH {
            return;
        }
        self.said.extend_from_slice(bytes);
        if self.settings_at.is_some() || self.said.len() < 8 {
            return;
        }
        if self.said[..6] != PREAMBLE {
            self.failed = Some("its settings aren't the kind this app knows");
            return;
        }
        // then the lengths of its id and of the list of settings it knows
        let n = 8 + self.said[6] as usize + self.said[7] as usize;
        if self.said.len() < n {
            return;
        }
        self.said.drain(..n);
        self.settings_at = Some(now + SETTINGS_S);
        let time = [&(util::now() as u64).to_le_bytes()[..], &(util::utc_offset() as i32).to_le_bytes()].concat();
        self.set(TIME, &time);
        self.set(PROTOCOL, &[3, 0, 0, 0, 0, 0, 0, 0]);
    }

    fn text_said(&mut self, bytes: &[u8]) {
        self.text.extend_from_slice(bytes);
        while let Some((id, payload)) = take_package(&mut self.text) {
            if id == READY && matches!(payload[..], [VERSION, _, _, _, 0 | 1]) {
                self.may_draw = true;
                self.shown = None;
            }
        }
    }

    fn token_said(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return; // it only says that it's still there
        }
        // it starts with one byte that isn't part of anything
        let skip = std::mem::take(&mut self.first_token) as usize;
        self.tokens.extend_from_slice(bytes.get(skip..).unwrap_or(&[]));
        while let Some((id, payload)) = take_package(&mut self.tokens) {
            if id == TOKEN && payload.len() == 4 {
                if let Some(c) = self.connection(TOKENS) {
                    c.queue(&package(TOKEN, &payload));
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------- the serial port

pub struct Port {
    h: HANDLE,
}

/// What a panel is talked to over: its port, or a made-up panel in the tests.
pub trait Wire {
    /// What has come, after waiting a moment for it. None once the panel has gone.
    fn read(&self) -> Option<Vec<u8>>;
    fn write(&self, bytes: &[u8]) -> bool;
}

/// how long read() waits for something to come
const READ_MS: u32 = 50;

impl Port {
    /// Open the panel's port. Err(true) if another program has it (MOZA Cockpit does while it runs).
    pub fn open(path: &str) -> Result<Port, bool> {
        unsafe {
            let h = CreateFileW(
                util::wide(path).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                return Err(matches!(GetLastError(), ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION));
            }
            let port = Port { h };
            let mut dcb: DCB = std::mem::zeroed();
            dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
            if GetCommState(h, &mut dcb) == 0 {
                return Err(false);
            }
            dcb.BaudRate = 2_000_000;
            dcb.ByteSize = 8;
            dcb.Parity = 0;
            dcb.StopBits = 0;
            // binary, with DTR and RTS on (without DTR the panel thinks nobody is there) and no flow control
            dcb._bitfield = 1 | 1 << 4 | 1 << 12;
            // a read gives what there is, or waits a little for the first byte; a write gives up after a second
            let times = COMMTIMEOUTS {
                ReadIntervalTimeout: u32::MAX,
                ReadTotalTimeoutMultiplier: u32::MAX,
                ReadTotalTimeoutConstant: READ_MS,
                WriteTotalTimeoutMultiplier: 0,
                WriteTotalTimeoutConstant: 1000,
            };
            if SetCommState(h, &dcb) == 0 || SetCommTimeouts(h, &times) == 0 {
                return Err(false);
            }
            // it talks whether anyone listens or not, and old bytes would be taken for its answer
            PurgeComm(h, PURGE_RXCLEAR | PURGE_TXCLEAR);
            Ok(port)
        }
    }
}

impl Wire for Port {
    /// (up to READ_MS from now)
    fn read(&self) -> Option<Vec<u8>> {
        let mut buf = [0u8; 1024];
        let mut got = 0u32;
        let ok = unsafe { ReadFile(self.h, buf.as_mut_ptr(), buf.len() as u32, &mut got, std::ptr::null_mut()) } != 0;
        ok.then(|| buf[..got as usize].to_vec())
    }

    fn write(&self, bytes: &[u8]) -> bool {
        let mut done = 0u32;
        bytes.is_empty()
            || (unsafe { WriteFile(self.h, bytes.as_ptr(), bytes.len() as u32, &mut done, std::ptr::null_mut()) } != 0
                && done as usize == bytes.len())
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    // The expected bytes are MobiFlight's own tests' (they cite MOZA's protocol guide), as moza-fcd-py has them.

    #[test]
    fn frames() {
        assert_eq!(frame(HELLO, TO_PANEL, &[]), hex("7e 00 00 12 9d"));
        assert_eq!(frame(0x80, FROM_PANEL, &[]), hex("7e 00 80 21 2c"));
        assert_eq!(frame(TUNNEL, TO_PANEL, &[HELLO]), hex("7e 01 43 12 00 e1"));
        // a 7e inside is sent and counted twice
        assert_eq!(frame(TUNNEL, TO_PANEL, &hex("7c 23 3c 01 7e")), hex("7e 05 43 12 7c 23 3c 01 7e 7e bd"));
        assert_eq!(
            frame(TUNNEL, TO_PANEL, &[&[STREAM][..], &data(0x1234, 0x1237, &[])].concat()),
            hex("7e 0a 43 12 7c 12 34 01 37 12 00 00 00 00 f6")
        );
    }

    #[test]
    fn frames_are_found_among_other_bytes() {
        let mut bytes = hex("01 02");
        bytes.extend(frame(TUNNEL, FROM_PANEL, &hex("7c 23 3c 01 7e")));
        bytes.extend(hex("7e 99"));
        bytes.extend(hex("7e 00 80 21 2c"));
        bytes.extend(hex("7e 00 80 21 2d")); // a wrong sum
        let want = vec![
            Message { command: TUNNEL, pair: FROM_PANEL, payload: hex("7c 23 3c 01 7e") },
            Message { command: 0x80, pair: FROM_PANEL, payload: vec![] },
        ];
        assert_eq!(Decoder::default().feed(&bytes), want);
        let mut d = Decoder::default();
        assert_eq!(bytes.iter().flat_map(|b| d.feed(&[*b])).collect::<Vec<_>>(), want);
    }

    #[test]
    fn stream_messages() {
        assert_eq!(syn(0x1234, SYN2, 0x1234, 0x1234, 2), hex("12 34 81 34 12 34 12 fd 02"));
        assert_eq!(ack(0x1234, 0x1238), hex("12 34 38 12"));
        assert_eq!(fin(0x1234, 0x1237), hex("12 34 00 37 12"));
        assert_eq!(
            request(&hex("23 3c 80 37 12 34 12 fc 03")),
            Some((9020, 0x1237, Request::Open { port: 0x1234, version: 3 }))
        );
        assert_eq!(request(&data(0x1234, 0x42, b"hello")), Some((0x1234, 0x42, Request::Data(b"hello"))));
        for wrong in ["23 3c 80 37 12 34 12 00 03", "12 34 01 37 12 ff ff ff ff", "12 34", ""] {
            assert_eq!(request(&hex(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn settings_and_grid() {
        assert_eq!(setting(SHOWS, &[1]), hex("ff 05 00 00 00 c8 1b b5 e1 18 00 00 00 01"));
        assert_eq!(
            setting(PROTOCOL, &[3, 0, 0, 0, 0, 0, 0, 0]),
            hex("ff 0c 00 00 00 03 28 c2 81 07 00 00 00 03 00 00 00 00 00 00 00")
        );
        assert_eq!(grid(), hex("32 0c 00 00 00 02 0e 00 18 00 02 00 00 5b 23 ee 02"));
        // one letter, too short to pack: what comes after the package's own five bytes
        let body = hex("01 00 01 00 01 01 00 41 01 00 01 00 01 87");
        assert_eq!(packed(2, 0x03, &body), hex("02 02 00 00 00 03 01 00 01 00 01 01 00 41 01 00 01 00 01 87"));
    }

    #[test]
    fn the_screens_brightness_is_found_among_the_settings() {
        let mut said = hex("01 00 00 00 00 05 00 04 00 00 00 00 00 00 00 00 06 00");
        assert_eq!(screen_level(&said), None);
        said.extend(setting(SHOWS, &[0]));
        said.extend(hex("ff ff 01"));
        said.extend(setting(SCREEN_LEVEL, &73u32.to_le_bytes()));
        assert_eq!(screen_level(&said), Some(73));
        assert_eq!(screen_level(&hex("01 28 00 00 00 05")), Some(40));
    }

    #[test]
    fn only_listed_commands_may_go_out() {
        for ok in [&[MODE, KEYS, 0][..], &[RANGE, LAMPS, 15], &[LED, 7, 1]] {
            assert!(allowed(SET, ok), "{ok:?}");
        }
        for no in [&[0x50, 1][..], &[MODE, 0, 0], &[RANGE, KEYS, 16], &[LED, 8, 1], &[LED, 0, 2], &[0x69, 1], &[]] {
            assert!(!allowed(SET, no), "{no:?}");
        }
        // nothing else at all, whatever its number: firmware, resets and the rest
        for c in (0u8..=255).filter(|c| ![HELLO, TUNNEL, ASK, SET].contains(c)) {
            assert!(!allowed(c, &[]) && !allowed(c, &[MODE, KEYS, 0]) && !allowed(c, &[STREAM]));
        }
        assert!(!allowed(TUNNEL, &[0x01]) && !allowed(HELLO, &[1]));
    }

    #[test]
    fn every_key_and_lamp_is_one_of_the_mcdus() {
        for (kind, last) in [(Kind::Ma3f, 74), (Kind::Mb7f, 71)] {
            let mut seen = std::collections::BTreeSet::new();
            for b in 1..=last {
                let k = kind.key(b).unwrap_or_else(|| panic!("{kind:?} button {b}"));
                assert!(seen.insert(k), "{kind:?} button {b} is a second {}", mcdu::key_name(k));
            }
            assert_eq!(kind.key(last + 1), None);
            assert!(mcdu::INDICATORS.iter().filter_map(|(_, i)| kind.lamp(*i)).all(|l| l < 8));
        }
        assert_eq!(Kind::Ma3f.key(74), mcdu::key_number("BLANK1"));
        assert_eq!(Kind::Mb7f.key(62), mcdu::key_number("MENU"));
        let l = Lights::new(Kind::Ma3f, 255, 128, 0, &[8, 14]);
        assert_eq!(l, Lights { screen: 100, keys: 8, lamps: 0, lit: 1 << 5 | 1 << 2 });
    }

    // ---- a made-up panel -----------------------------------------------------------------

    struct Stream {
        service: u16,
        host: u16,
        isn: u16,
        peer_isn: u16,
        open: bool,
        out: VecDeque<Vec<u8>>,
        in_flight: Option<u16>,
        got: Vec<u8>,
    }

    /// The panel's side, from the same notes: it shows that the two halves agree, not that a real panel does.
    #[derive(Default)]
    pub(crate) struct Panel {
        pub(crate) out: Vec<u8>,
        decoder: Decoder,
        streams: BTreeMap<u16, Stream>,
        settings: BTreeMap<u32, Vec<u8>>,
        shows: Vec<u8>,
        groups: BTreeMap<(u8, u8), u8>,
        lamps: BTreeMap<u8, u8>,
        rows: Vec<(String, Vec<u8>)>,
        sequence: u32,
        wholes: usize,
        changes: Vec<usize>,
        token_back: bool,
        /// it says it's still there on the tokens' connection before anything else
        early: bool,
        /// how many of the next frames it doesn't hear
        deaf: usize,
        /// it sends its log all the time
        chatty: bool,
    }

    impl Panel {
        pub(crate) fn new() -> Panel {
            let mut p = Panel { rows: vec![(String::new(), vec![]); ROWS], ..Default::default() };
            p.settings.insert(SCREEN_LEVEL, 73u32.to_le_bytes().to_vec());
            p.groups.extend([((MODE, KEYS), 1), ((MODE, LAMPS), 0), ((RANGE, KEYS), 5), ((RANGE, LAMPS), 6)]);
            p
        }

        fn say(&mut self, command: u8, payload: &[u8]) {
            if self.chatty {
                self.out.extend(frame(0x0E, FROM_PANEL, b"\x01hello"));
            }
            self.out.extend(frame(command, FROM_PANEL, payload));
        }

        fn stream(&mut self, wire: &[u8], reply: bool) {
            let (outer, inner) = if reply { (TUNNEL | REPLY, STREAM | REPLY) } else { (TUNNEL, STREAM) };
            self.say(outer, &[&[inner], wire].concat());
        }

        fn connect(&mut self, services: &[u16]) {
            for s in services {
                let port = 0x1234 + (s - 9000);
                let isn = 0x2000;
                let new = Stream {
                    service: *s,
                    host: 0,
                    isn,
                    peer_isn: 0,
                    open: false,
                    out: VecDeque::new(),
                    in_flight: None,
                    got: vec![],
                };
                self.streams.insert(port, new);
                self.stream(&syn(*s, SYN1, isn, port, 3), false);
            }
        }

        fn queue(&mut self, port: u16, bytes: &[u8]) {
            let s = self.streams.get_mut(&port).unwrap();
            s.out.extend(bytes.chunks(CHUNK).map(|c| c.to_vec()));
            self.pump(port);
        }

        fn pump(&mut self, port: u16) {
            let s = self.streams.get_mut(&port).unwrap();
            if s.in_flight.is_some() || s.out.is_empty() {
                return;
            }
            s.isn += 1;
            s.in_flight = Some(s.isn);
            let wire = data(s.host, s.isn, &s.out[0]);
            self.stream(&wire, false);
        }

        /// It's unplugged and back: it keeps its settings and lights, and nothing else.
        pub(crate) fn replugged(self) -> Panel {
            Panel { settings: self.settings, groups: self.groups, ..Panel::new() }
        }

        pub(crate) fn screen_level(&self) -> u32 {
            u32_at(&self.settings[&SCREEN_LEVEL], 0).unwrap()
        }

        pub(crate) fn lights_as_new(&self) -> bool {
            self.groups == Panel::new().groups
        }

        /// Close one of its connections, as when the screen's board drops it.
        fn close(&mut self, service: u16) {
            let s = self.streams.values_mut().find(|s| s.service == service).unwrap();
            s.isn += 1;
            let wire = fin(s.host, s.isn);
            self.stream(&wire, false);
        }

        pub(crate) fn feed(&mut self, bytes: &[u8]) {
            for m in self.decoder.feed(bytes) {
                assert_eq!(m.pair, TO_PANEL);
                assert!(allowed(m.command, &m.payload));
                if self.deaf > 0 {
                    self.deaf -= 1;
                    continue;
                }
                match (m.command, &m.payload[..]) {
                    (HELLO, _) => self.say(0x80, &[]),
                    (TUNNEL, [HELLO]) => {
                        self.say(TUNNEL | REPLY, &[REPLY]);
                        if self.streams.is_empty() {
                            self.connect(&[SETTINGS, TEXT, TOKENS]);
                        }
                    }
                    (ASK, [what, group, ..]) => {
                        let v = self.groups[&(*what, *group)];
                        self.say(ASK | REPLY, &[*what, *group, v]);
                    }
                    (SET, [LED, lamp, on]) => drop(self.lamps.insert(*lamp, *on)),
                    (SET, [what, group, v]) => drop(self.groups.insert((*what, *group), *v)),
                    (TUNNEL, [c, rest @ ..]) if c & REPLY != 0 => {
                        let port = u16::from_be_bytes([rest[0], rest[1]]);
                        let Some(s) = self.streams.get_mut(&port) else { continue };
                        if s.in_flight == u16_at(rest, 2) {
                            s.in_flight = None;
                            s.out.pop_front();
                            self.pump(port);
                        }
                    }
                    (TUNNEL, [_, rest @ ..]) => self.asked(rest),
                    _ => unreachable!(),
                }
            }
        }

        fn asked(&mut self, b: &[u8]) {
            let (port, isn) = (u16::from_be_bytes([b[0], b[1]]), u16_at(b, 3).unwrap());
            let Some(s) = self.streams.get_mut(&port) else { return };
            if b[2] == SYN2 {
                s.host = u16_at(b, 5).unwrap();
                s.peer_isn = isn;
                let (first, service, host) = (!std::mem::replace(&mut s.open, true), s.service, s.host);
                self.stream(&ack(host, isn), true);
                if first && service == SETTINGS {
                    let mut all =
                        hex("07 01 00 00 00 00 02 01 aa bb 01 01 00 00 00 00 05 00 04 00 00 00 00 00 00 00 00 06 00");
                    for (id, v) in &self.settings {
                        all.extend(setting(*id, v));
                    }
                    self.queue(port, &all);
                } else if first && service == TOKENS {
                    if self.early {
                        self.streams.get_mut(&port).unwrap().out.push_back(vec![]);
                    }
                    self.queue(port, &[&[0xFF][..], &package(TOKEN, &[1, 2, 3, 4])].concat());
                }
                return;
            }
            let (_, _, what) = request(b).unwrap();
            let new = isn == s.peer_isn + 1;
            if new {
                s.peer_isn = isn;
                if let Request::Data(d) = &what {
                    s.got.extend_from_slice(d);
                }
            }
            let wire = ack(s.host, s.peer_isn);
            let host = s.host;
            self.stream(&wire, true);
            if new && what == Request::Close {
                let s = self.streams.get_mut(&port).unwrap();
                s.isn += 1;
                let wire = fin(host, s.isn);
                self.stream(&wire, false);
            }
            self.use_it(port);
        }

        fn use_it(&mut self, port: u16) {
            let s = self.streams.get_mut(&port).unwrap();
            if s.service == SETTINGS {
                while s.got.len() >= 9 && s.got.len() >= 9 + u32_at(&s.got, 1).unwrap() as usize {
                    let n = 9 + u32_at(&s.got, 1).unwrap() as usize;
                    let f: Vec<u8> = s.got.drain(..n).collect();
                    assert_eq!((f[0], u32_at(&f, 5).unwrap()), (0xFF, crc(&f[9..])));
                    let id = u32_at(&f, 9).unwrap();
                    if id == SHOWS {
                        self.shows.push(f[13]);
                    }
                    self.settings.insert(id, f[13..].to_vec());
                }
                return;
            }
            while let Some((id, p)) = take_package(&mut self.streams.get_mut(&port).unwrap().got) {
                match id {
                    TOKEN => self.token_back = p == [1, 2, 3, 4],
                    GRID => self.queue(port, &package(READY, &[2, 0, 0x33, 0x23, 0])),
                    WHOLE | CHANGES => self.paint(id, &p),
                    _ => panic!("package {id:#x}"),
                }
            }
        }

        fn paint(&mut self, id: u8, p: &[u8]) {
            use std::io::Read;
            let sequence = u32_at(p, 1).unwrap();
            assert!(sequence > self.sequence, "the panel only takes higher numbers");
            self.sequence = sequence;
            let mut body = p[6..].to_vec();
            if p[5] & 0x08 != 0 {
                let mut un = Vec::new();
                flate2::read::ZlibDecoder::new(&p[10..]).read_to_end(&mut un).unwrap();
                assert_eq!(un.len() as u32, u32::from_be_bytes(p[6..10].try_into().unwrap()));
                body = un;
            }
            let mut i = 1;
            for _ in 0..body[0] {
                let n = u16_at(&body, i + 4).unwrap() as usize;
                let text = String::from_utf8(body[i + 6..i + 6 + n].to_vec()).unwrap();
                assert_eq!(text.chars().count(), body[i + 3] as usize);
                self.rows[body[i] as usize].0 = text;
                i += 6 + n;
            }
            let count = body[i];
            i += 1;
            for _ in 0..count {
                self.rows[body[i] as usize].1 = body[i + 4..i + 4 + COLS].to_vec();
                i += 4 + COLS;
            }
            assert_eq!(i, body.len());
            if id == WHOLE {
                self.wholes += 1;
            } else {
                self.changes.push(count as usize);
            }
        }
    }

    /// Pass bytes to and fro for this long.
    fn run(s: &mut Session, p: &mut Panel, now: &mut f64, secs: f64) {
        for _ in 0..(secs / 0.01).round() as usize {
            *now += 0.01;
            p.feed(&s.take());
            s.feed(&std::mem::take(&mut p.out), *now);
        }
    }

    fn page(text: &str) -> Screen {
        let mut s = Screen::default();
        s.put(3, 2, text, Color::Green, false);
        s.put(4, 0, "small", Color::Grey, true);
        s
    }

    fn started(p: &mut Panel) -> (Session, f64) {
        let mut now = 100.0;
        let mut s = Session::new(now, Before::default());
        s.show(&page("HELLO ☐"));
        s.light(Lights { screen: 90, keys: 9, lamps: 12, lit: 0b10 });
        run(&mut s, p, &mut now, 8.0);
        assert_eq!(s.failed(), None);
        assert!(s.ready());
        (s, now)
    }

    #[test]
    fn a_panel_gets_our_page_and_is_put_back_as_it_was() {
        let mut p = Panel::new();
        let (mut s, mut now) = started(&mut p);
        assert_eq!(p.shows, [OWN_PAGES, OUR_PAGES]);
        assert!(p.token_back);
        assert_eq!(p.rows[3].0, format!("{:<24}", "  HELLO □"));
        assert_eq!((p.rows[3].1[2], p.rows[4].1[0]), (0x84, 0x07));
        assert_eq!(p.settings[&SCREEN_LEVEL], 90u32.to_le_bytes());
        assert_eq!((p.groups[&(MODE, KEYS)], p.groups[&(RANGE, KEYS)], p.groups[&(RANGE, LAMPS)]), (0, 9, 12));
        assert_eq!(p.lamps, BTreeMap::from([(1, 1)]));
        // a change sends only its own row, and the whole screen still comes every so often
        let (wholes, changes) = (p.wholes, p.changes.len());
        s.show(&page("BYE"));
        run(&mut s, &mut p, &mut now, 1.6);
        assert_eq!(p.rows[3].0.trim(), "BYE");
        assert_eq!(p.changes[changes..], [1]);
        assert!((2..=3).contains(&(p.wholes - wholes)));
        // the end: its own pages, brightness and lights again
        s.stop(now);
        let at = now;
        while !s.stopped(now) {
            run(&mut s, &mut p, &mut now, 0.01);
        }
        assert!(now - at < 1.0, "it took {:.1} s to say goodbye", now - at);
        assert_eq!(p.shows, [OWN_PAGES, OUR_PAGES, OWN_PAGES]);
        assert_eq!(p.settings[&SCREEN_LEVEL], 73u32.to_le_bytes());
        assert_eq!(p.groups, Panel::new().groups);
        assert_eq!(p.lamps, BTreeMap::from([(1, 0)]));
    }

    #[test]
    fn what_the_panel_misses_is_sent_again() {
        let mut p = Panel { deaf: 2, chatty: true, ..Panel::new() };
        let (mut s, mut now) = started(&mut p);
        p.deaf = 3;
        s.show(&page("AGAIN"));
        run(&mut s, &mut p, &mut now, 4.0);
        assert_eq!(p.rows[3].0.trim(), "AGAIN");
        assert_eq!(s.failed(), None);
    }

    #[test]
    fn a_panel_that_starts_over_gets_the_page_again() {
        let mut p = Panel::new();
        let (mut s, mut now) = started(&mut p);
        p.streams.clear();
        p.rows = vec![(String::new(), vec![]); ROWS];
        p.shows.clear();
        p.sequence = 0;
        p.connect(&[SETTINGS, TEXT, TOKENS]);
        run(&mut s, &mut p, &mut now, 6.0);
        assert!(s.ready());
        assert_eq!(p.shows, [OWN_PAGES, OUR_PAGES]);
        assert_eq!(p.rows[3].0.trim(), "HELLO □");
    }

    #[test]
    fn a_page_connection_that_closes_is_noticed() {
        for service in [TEXT, SETTINGS] {
            let mut p = Panel::new();
            let (mut s, mut now) = started(&mut p);
            p.close(service);
            run(&mut s, &mut p, &mut now, 1.0);
            assert!(!s.ready(), "{service}");
            assert!(s.connection(service).is_none());
            // the panel opens it again, and gets the page
            p.streams.retain(|_, c| c.service != service);
            p.rows = vec![(String::new(), vec![]); ROWS];
            p.connect(&[service]);
            run(&mut s, &mut p, &mut now, 6.0);
            assert!(s.ready(), "{service}");
            assert_eq!(p.rows[3].0.trim(), "HELLO □");
            // or it doesn't: that's given up, so everything starts again
            p.close(service);
            run(&mut s, &mut p, &mut now, 21.0);
            assert_eq!(s.failed(), Some("it didn't get ready"), "{service}");
        }
    }

    #[test]
    fn a_token_after_an_empty_message_still_goes_back() {
        let mut p = Panel { early: true, ..Panel::new() };
        started(&mut p);
        assert!(p.token_back);
    }

    #[test]
    fn a_silent_panel_is_given_up() {
        let mut now = 0.0;
        let mut s = Session::new(now, Before::default());
        let mut p = Panel { deaf: usize::MAX, ..Panel::new() };
        run(&mut s, &mut p, &mut now, 21.0);
        assert_eq!(s.failed(), Some("it doesn't answer"));
        // or one that goes quiet later
        let mut p = Panel::new();
        let (mut s, mut now) = started(&mut p);
        p.deaf = usize::MAX;
        run(&mut s, &mut p, &mut now, 10.0);
        assert_eq!(s.failed(), Some("it stopped answering"));
    }
}
