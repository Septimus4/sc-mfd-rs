//! Client for Star Citizen's local telemetry stream (gRPC on 127.0.0.1:2942).
//!
//! The game serves sc.game.telemetry.v1.GameTelemetryService/TelemetryStream when Game Telemetry is on in its options
//! (Comms, FOIP, VR & Head Tracking). Since 5.0 each call carries the game's passphrase (see passphrase.rs). This only
//! ever calls that read-only stream, over a tiny HTTP/2 client of its own. The message layout comes from the game exe
//! itself (see load_schema), so it follows patches; if that can't be read, the 5.0 one built into the app is used.
use crate::proto::{self, Msg, Pool};
use crate::{passphrase, procs, util};
use base64::Engine;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PACKAGE: &str = "sc.game.telemetry.v1";
pub const FILES: [&str; 2] = ["sc/game/telemetry/v1/types.proto", "sc/game/telemetry/v1/api.proto"];
/// The 5.0 schema, as `describe` prints it.
const BUILT_IN: &str = include_str!("../docs/telemetry-schema-live.proto");
pub const FRAMES: [&str; 5] = ["vehicle", "weapons", "actor", "turret", "game"];
pub const STALE_S: f64 = 5.0;
pub const STALL_S: f64 = 15.0;
const RETRY_S: f64 = 3.0;

fn schema_cache() -> std::path::PathBuf {
    util::data().join("telemetry_schema.json")
}

// ---- the schema, from the game's exe -----------------------------------------------------------------------

fn allowed(field: u64, wt: u64) -> bool {
    match field {
        1..=9 | 12 => wt == 2,
        10 | 11 => wt == 0 || wt == 2,
        _ => false,
    }
}

/// End offset of the FileDescriptorProto starting at `start`.
fn walk(buf: &[u8], start: usize) -> usize {
    let (mut i, mut last) = (start, 0u64);
    while i < buf.len() {
        let mut j = i;
        let Some(tag) = proto::varint(buf, &mut j) else { break };
        let (field, wt) = (tag >> 3, tag & 7);
        if !allowed(field, wt) || field < last {
            break;
        }
        if wt == 2 {
            let mut k = j;
            let Some(n) = proto::varint(buf, &mut k) else { break };
            if k + n as usize > buf.len() || n > 8_000_000 {
                break;
            }
            i = k + n as usize;
        } else {
            let mut k = j;
            if proto::varint(buf, &mut k).is_none() {
                break;
            }
            i = k;
        }
        last = field;
        if field == 12 {
            break;
        }
    }
    i
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let mut i = from;
    let last = hay.len() - needle.len();
    while i <= last {
        {
            let p = hay[i..=last].iter().position(|&b| b == first)?;
            i += p;
            if &hay[i..i + needle.len()] == needle {
                return Some(i);
            }
            i += 1;
        }
    }
    None
}

struct Mapped {
    file: windows_sys::Win32::Foundation::HANDLE,
    map: windows_sys::Win32::Foundation::HANDLE,
    view: windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

impl Mapped {
    fn open(path: &str) -> Option<Mapped> {
        use windows_sys::Win32::Foundation::*;
        use windows_sys::Win32::Storage::FileSystem::*;
        use windows_sys::Win32::System::Memory::*;
        let len = std::fs::metadata(path).ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        unsafe {
            let w = util::wide(path);
            let file = CreateFileW(
                w.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                return None;
            }
            let map = CreateFileMappingW(file, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
            if map.is_null() {
                CloseHandle(file);
                return None;
            }
            let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
            if view.Value.is_null() {
                CloseHandle(map);
                CloseHandle(file);
                return None;
            }
            Some(Mapped { file, map, view, len })
        }
    }

    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.view.Value as *const u8, self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Memory::UnmapViewOfFile(self.view);
            windows_sys::Win32::Foundation::CloseHandle(self.map);
            windows_sys::Win32::Foundation::CloseHandle(self.file);
        }
    }
}

/// {file name: serialized FileDescriptorProto} found in the exe.
pub fn extract(exe: &str) -> Result<HashMap<String, Vec<u8>>, String> {
    let m = Mapped::open(exe).ok_or_else(|| format!("{exe} couldn't be opened"))?;
    let buf = m.bytes();
    let mut out = HashMap::new();
    for name in FILES {
        let mut needle = vec![0x0a, name.len() as u8];
        needle.extend_from_slice(name.as_bytes());
        let mut pos = find(buf, &needle, 0);
        while let Some(p) = pos {
            if out.contains_key(name) {
                break;
            }
            let blob = buf[p..walk(buf, p)].to_vec();
            if let Some((n, pkg, any)) = proto::file_summary(&blob) {
                if n == name && pkg == PACKAGE && any {
                    out.insert(name.to_string(), blob);
                    break;
                }
            }
            pos = find(buf, &needle, p + 1);
        }
    }
    let missing: Vec<&str> = FILES.iter().copied().filter(|n| !out.contains_key(*n)).collect();
    if !missing.is_empty() {
        return Err(format!("telemetry schema not found in {exe}: {missing:?}"));
    }
    Ok(out)
}

/// This game build's schema from its exe (cached, because reading it takes a moment), else the one built in. Returns
/// (the schema, where it came from).
pub fn load_schema(exe: Option<&str>) -> Result<(Schema, &'static str), String> {
    if let Some(exe) = exe {
        match from_exe(exe) {
            Ok(found) => return Ok(found),
            Err(e) => log::warn!("couldn't read the telemetry schema from the game ({e}); using the built-in one"),
        }
    }
    Ok((Schema::new(Pool::from_text(BUILT_IN)?)?, "the app"))
}

fn from_exe(exe: &str) -> Result<(Schema, &'static str), String> {
    let (size, mtime) = stamp(exe).ok_or("its file can't be opened")?;
    let key = json!({"exe": exe, "size": size, "mtime": mtime});
    let engine = base64::engine::general_purpose::STANDARD;
    let cache = util::read_json(&schema_cache()).unwrap_or(json!({}));
    if ["exe", "size", "mtime"].iter().all(|k| cache.get(*k) == key.get(*k)) {
        let blobs: Option<HashMap<String, Vec<u8>>> = cache["files"]
            .as_object()
            .and_then(|files| files.iter().map(|(n, b)| Some((n.clone(), engine.decode(b.as_str()?).ok()?))).collect());
        if let Some(s) = blobs.and_then(|b| build(&b).ok()) {
            return Ok((s, "cache"));
        }
    }
    let blobs = extract(exe)?;
    let schema = build(&blobs)?;
    log::info!("read telemetry schema from {exe}");
    let mut kept = key;
    kept["files"] = blobs.iter().map(|(n, b)| (n.clone(), json!(engine.encode(b)))).collect();
    if let Err(e) = util::write_json(&schema_cache(), &kept) {
        log::warn!("couldn't keep a copy of the telemetry schema: {e}");
    }
    Ok((schema, "game"))
}

/// (size, when it was last changed) of a file, which tells one build of the game from another.
fn stamp(path: &str) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let when = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    Some((meta.len(), when.map(|d| d.as_secs()).unwrap_or(0)))
}

pub struct Schema {
    pub pool: Arc<Pool>,
    pub response: String,
    pub path: String,
}

impl Schema {
    fn new(pool: Pool) -> Result<Schema, String> {
        let svc = format!("{PACKAGE}.GameTelemetryService");
        let methods = pool.services.get(&svc).ok_or("GameTelemetryService not found")?;
        let stream = methods.iter().find(|m| m.name == "TelemetryStream").ok_or("TelemetryStream not found")?;
        Ok(Schema { response: stream.output.clone(), path: format!("/{svc}/TelemetryStream"), pool: Arc::new(pool) })
    }
}

fn pool_of(blobs: &HashMap<String, Vec<u8>>) -> Result<Pool, String> {
    let mut pool = Pool::default();
    for name in FILES {
        pool.add_file(blobs.get(name).ok_or("schema file missing")?)?;
    }
    Ok(pool)
}

pub fn build(blobs: &HashMap<String, Vec<u8>>) -> Result<Schema, String> {
    Schema::new(pool_of(blobs)?)
}

// ---- a tiny HTTP/2 client, for one server-streaming call ----------------------------------------------------

fn hpack_int(out: &mut Vec<u8>, first: u8, prefix_bits: u8, mut v: usize) {
    let max = (1usize << prefix_bits) - 1;
    if v < max {
        out.push(first | v as u8);
        return;
    }
    out.push(first | max as u8);
    v -= max;
    while v >= 128 {
        out.push((v % 128 + 128) as u8);
        v /= 128;
    }
    out.push(v as u8);
}

fn hpack_str(out: &mut Vec<u8>, s: &str) {
    hpack_int(out, 0, 7, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn frame(out: &mut Vec<u8>, ty: u8, flags: u8, stream: u32, payload: &[u8]) {
    let n = payload.len();
    out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8, ty, flags]);
    out.extend_from_slice(&(stream & 0x7FFF_FFFF).to_be_bytes());
    out.extend_from_slice(payload);
}

/// Reading a header block (HPACK): just enough to find the call's `grpc-status`. Its name isn't in HPACK's own table
/// and there's one call per connection, so it always comes spelled out, plain or Huffman coded.
mod hpack {
    const NAME: &[u8] = b"grpc-status";

    fn int(b: &[u8], i: &mut usize, bits: u8) -> Option<usize> {
        let max = (1usize << bits) - 1;
        let mut v = (*b.get(*i)? as usize) & max;
        *i += 1;
        if v == max {
            for shift in (0..28).step_by(7) {
                let c = *b.get(*i)? as usize;
                *i += 1;
                v += (c & 0x7f) << shift;
                if c & 0x80 == 0 {
                    return Some(v);
                }
            }
            return None;
        }
        Some(v)
    }

    /// (Huffman coded, the bytes)
    fn text<'a>(b: &'a [u8], i: &mut usize) -> Option<(bool, &'a [u8])> {
        let coded = b.get(*i)? & 0x80 != 0;
        let n = int(b, i, 7)?;
        let t = b.get(*i..i.checked_add(n)?)?;
        *i += n;
        Some((coded, t))
    }

    /// The Huffman codes for the letters of `grpc-status` and for digits: (code, its length in bits).
    fn code(c: u8) -> (u32, u32) {
        match c {
            b'0'..=b'2' => ((c - b'0') as u32, 5),
            b'3'..=b'9' => (0x19 + (c - b'3') as u32, 6),
            b'a' => (0x3, 5),
            b'c' => (0x4, 5),
            b's' => (0x8, 5),
            b't' => (0x9, 5),
            b'-' => (0x16, 6),
            b'g' => (0x26, 6),
            b'p' => (0x2b, 6),
            b'r' => (0x2c, 6),
            _ => (0x2d, 6), // u
        }
    }

    pub fn huffman(text: &[u8]) -> Vec<u8> {
        let (mut out, mut bits, mut n) = (Vec::new(), 0u64, 0u32);
        for &c in text {
            let (code, len) = code(c);
            bits = (bits << len) | code as u64;
            n += len;
            while n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
            }
        }
        if n > 0 {
            out.push(((bits << (8 - n)) as u8) | (0xff >> n)); // padded with ones
        }
        out
    }

    /// The call's gRPC status in this header block, if it's there.
    pub fn grpc_status(b: &[u8]) -> Option<u32> {
        let name_coded = huffman(NAME);
        let mut i = 0;
        while i < b.len() {
            let first = b[i];
            if first & 0x80 != 0 {
                int(b, &mut i, 7)?; // a whole header from the table
                continue;
            }
            if first & 0xe0 == 0x20 {
                int(b, &mut i, 5)?; // the table's size
                continue;
            }
            let index = int(b, &mut i, if first & 0x40 != 0 { 6 } else { 4 })?;
            let ours = index == 0 && {
                let (coded, name) = text(b, &mut i)?;
                name == if coded { &name_coded[..] } else { NAME }
            };
            let (coded, value) = text(b, &mut i)?;
            if ours {
                // gRPC's codes are 0 to 16
                return (0..=16u32).find(|n| {
                    let t = n.to_string();
                    value == if coded { huffman(t.as_bytes()) } else { t.into_bytes() }
                });
            }
        }
        None
    }
}

#[derive(Debug, PartialEq)]
pub enum End {
    Ended,
    Stalled,
    Refused,
    /// the game ended the call and said why: a gRPC status that isn't 0
    Status(u32),
    Error(String),
}

/// gRPC statuses the game's telemetry uses
const EXHAUSTED: u32 = 8;
const UNAVAILABLE: u32 = 14;
const UNAUTHENTICATED: u32 = 16;

/// Open the stream and hand each message to `each`. Returns how it ended.
fn stream(
    address: &str,
    path: &str,
    pass: Option<&str>,
    each: &mut dyn FnMut(Vec<u8>),
    last_frame: &dyn Fn() -> f64,
) -> End {
    let addr = match address.to_socket_addrs().ok().and_then(|mut a| a.next()) {
        Some(a) => a,
        None => return End::Error("bad address".into()),
    };
    let mut sock = match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused || e.kind() == std::io::ErrorKind::TimedOut => {
            return End::Refused
        }
        Err(e) => return End::Error(e.to_string()),
    };
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    let mut out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
    let mut settings = Vec::new();
    settings.extend_from_slice(&[0, 2, 0, 0, 0, 0]); // ENABLE_PUSH = 0
    settings.extend_from_slice(&[0, 4]);
    settings.extend_from_slice(&(16u32 << 20).to_be_bytes()); // INITIAL_WINDOW_SIZE
    frame(&mut out, 4, 0, 0, &settings);
    frame(&mut out, 8, 0, 0, &((16u32 << 20) - 65535).to_be_bytes());
    let mut h = Vec::new();
    h.push(0x83); // :method POST
    h.push(0x86); // :scheme http
    hpack_int(&mut h, 0x00, 4, 4); // :path, literal without indexing
    hpack_str(&mut h, path);
    hpack_int(&mut h, 0x00, 4, 1); // :authority
    hpack_str(&mut h, address);
    hpack_int(&mut h, 0x00, 4, 31); // content-type
    hpack_str(&mut h, "application/grpc");
    h.push(0x00);
    hpack_str(&mut h, "te");
    hpack_str(&mut h, "trailers");
    if let Some(pass) = pass {
        hpack_int(&mut h, 0x10, 4, 23); // authorization, marked never to be indexed: it's a secret
        hpack_str(&mut h, &format!("Bearer {pass}"));
    }
    frame(&mut out, 1, 0x4, 1, &h);
    frame(&mut out, 0, 0x1, 1, &[0, 0, 0, 0, 0]); // the empty request, and the end of ours
    if let Err(e) = sock.write_all(&out) {
        return End::Error(e.to_string());
    }
    let started = util::now();
    let mut buf: Vec<u8> = Vec::new();
    let mut msgbuf: Vec<u8> = Vec::new();
    let mut headers: Vec<u8> = Vec::new();
    let mut last_headers = false;
    let mut tmp = [0u8; 65536];
    // what's been read since the game was last told there's room for more
    let mut unsaid = 0u32;
    loop {
        // whole frames first
        while buf.len() >= 9 {
            let n = ((buf[0] as usize) << 16) | ((buf[1] as usize) << 8) | buf[2] as usize;
            if buf.len() < 9 + n {
                break;
            }
            let (ty, flags) = (buf[3], buf[4]);
            let sid = u32::from_be_bytes([buf[5], buf[6], buf[7], buf[8]]) & 0x7FFF_FFFF;
            let payload: Vec<u8> = buf[9..9 + n].to_vec();
            buf.drain(..9 + n);
            let mut reply = Vec::new();
            match ty {
                0 => {
                    let mut p = &payload[..];
                    if flags & 0x8 != 0 && !p.is_empty() {
                        let pad = p[0] as usize;
                        p = &p[1..p.len().saturating_sub(pad).max(1)];
                    }
                    if sid == 1 {
                        msgbuf.extend_from_slice(p);
                        while msgbuf.len() >= 5 {
                            let len = u32::from_be_bytes([msgbuf[1], msgbuf[2], msgbuf[3], msgbuf[4]]) as usize;
                            if msgbuf.len() < 5 + len {
                                break;
                            }
                            let m = msgbuf[5..5 + len].to_vec();
                            let compressed = msgbuf[0] != 0;
                            msgbuf.drain(..5 + len);
                            if !compressed {
                                each(m);
                            }
                        }
                    }
                    // it may send 16 MB ahead, so it needn't be answered (and have to read it) for every message
                    unsaid += n as u32;
                    if unsaid >= 1 << 20 {
                        frame(&mut reply, 8, 0, 0, &unsaid.to_be_bytes());
                        if flags & 0x1 == 0 {
                            frame(&mut reply, 8, 0, sid, &unsaid.to_be_bytes());
                        }
                        unsaid = 0;
                    }
                    if sid == 1 && flags & 0x1 != 0 {
                        return End::Ended;
                    }
                }
                1 | 9 if sid == 1 => {
                    // a header block can go on in CONTINUATION frames (9), which have no flags but END_HEADERS
                    let mut p = &payload[..];
                    if ty == 1 {
                        headers.clear();
                        last_headers = flags & 0x1 != 0;
                        if flags & 0x8 != 0 && !p.is_empty() {
                            let pad = p[0] as usize;
                            p = &p[1..p.len().saturating_sub(pad).max(1)];
                        }
                        if flags & 0x20 != 0 {
                            p = p.get(5..).unwrap_or(&[]);
                        }
                    }
                    headers.extend_from_slice(p);
                    if flags & 0x4 != 0 && last_headers {
                        return match hpack::grpc_status(&headers) {
                            None | Some(0) => End::Ended,
                            Some(n) => End::Status(n),
                        };
                    }
                }
                3 => {
                    if sid == 1 {
                        return End::Error("stream reset".into());
                    }
                }
                4 => {
                    if flags & 0x1 == 0 {
                        frame(&mut reply, 4, 0x1, 0, &[]);
                    }
                }
                6 => {
                    if flags & 0x1 == 0 {
                        frame(&mut reply, 6, 0x1, 0, &payload);
                    }
                }
                7 => return End::Ended,
                _ => {}
            }
            if !reply.is_empty() {
                if let Err(e) = sock.write_all(&reply) {
                    return End::Error(e.to_string());
                }
            }
        }
        if util::now() - f64::max(started, last_frame()) > STALL_S {
            return End::Stalled;
        }
        match sock.read(&mut tmp) {
            Ok(0) => return End::Ended,
            Ok(k) => buf.extend_from_slice(&tmp[..k]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::ConnectionReset
                    || e.kind() == std::io::ErrorKind::ConnectionAborted =>
            {
                return End::Ended
            }
            Err(e) => return End::Error(e.to_string()),
        }
    }
}

// ---- the stream's latest frames ----------------------------------------------------------------------------

/// The contract you're tracking, as the game's HUD shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contract {
    pub title: String,
    pub giver: String,
    pub objective: String,
    pub done: u32,
    pub total: u32,
    /// when it runs out (epoch seconds), if it does
    pub ends_at: Option<f64>,
}

#[derive(Default)]
struct State {
    connected: bool,
    status: String,
    schema_from: Option<&'static str>,
    last_frame: f64,
    /// the last frame's number: the same one again means the game has stopped making new ones
    sequence: Option<i64>,
    events: VecDeque<(f64, String)>,
    frames: HashMap<&'static str, (Msg, f64)>,
    contract: Option<Contract>,
    /// goes up with every new frame, so nobody has to read the same one twice
    version: u64,
}

impl State {
    /// One message from the stream. It's a full snapshot, except for events and the contract, which come once.
    fn take(&mut self, resp: &Msg, now: f64) {
        let numbered = resp.has_field_named("header") && resp.has("header");
        if numbered {
            let n = resp.msg("header").i64("sequence");
            if self.sequence.replace(n) == Some(n) {
                return;
            }
        }
        for kind in FRAMES {
            if resp.has_field_named(kind) && resp.has(kind) {
                self.frames.insert(kind, (resp.msg(kind), now));
            } else if numbered {
                self.frames.remove(kind); // since 5.0, a part that's missing doesn't apply now
            }
        }
        if let Some((actor, _)) = self.frames.get("actor").filter(|_| numbered) {
            let st = actor.msg("state");
            if !st.has("tracked_contract") {
                self.contract = None;
            } else if st.msg("tracked_contract").has("details") {
                let d = st.msg("tracked_contract").msg("details");
                self.contract = Some(Contract {
                    title: d.str("title"),
                    giver: d.str("giver_name"),
                    objective: d.msg("current_objective").str("text"),
                    done: d.i64("objectives_completed").max(0) as u32,
                    total: d.i64("objectives_total").max(0) as u32,
                    ends_at: d.has("ends_at_unix_ms").then(|| d.f64("ends_at_unix_ms") / 1000.0),
                });
            }
        } else if numbered {
            self.contract = None;
        }
        if resp.has_field_named("events") && resp.has("events") {
            for ev in resp.msg("events").msgs("events") {
                let (name, _) = ev.enum_value("type");
                let n = name.map(|n| n.replace("GAME_EVENT_TYPE_", "")).unwrap_or_else(|| ev.i64("type").to_string());
                if self.events.len() == 20 {
                    self.events.pop_front();
                }
                self.events.push_back((now, n));
            }
        }
        self.last_frame = now;
        self.version += 1;
    }
}

/// How the link to the game is, in the words the MFD and the editor show. The editor explains each (editor.js,
/// TELEMETRY), and the ones in NEEDS_YOU are for you to put right.
pub const TELEMETRY_OFF: &str = "TELEMETRY OFF IN GAME";
pub const NO_PASSPHRASE: &str = "NO PASSPHRASE FOUND";
pub const PASSPHRASE_REFUSED: &str = "PASSPHRASE REFUSED";
pub const NEEDS_YOU: [&str; 3] = [TELEMETRY_OFF, NO_PASSPHRASE, PASSPHRASE_REFUSED];

pub struct GameTelemetry {
    pub address: String,
    /// the passphrase in config.json, or empty to use the game's own
    passphrase: String,
    st: Mutex<State>,
}

impl GameTelemetry {
    pub fn new(address: &str, passphrase: &str) -> Arc<Self> {
        Arc::new(GameTelemetry {
            address: address.to_string(),
            passphrase: passphrase.to_string(),
            st: Mutex::new(State { status: "WAITING FOR GAME".into(), ..Default::default() }),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || {
                let mut schema = None;
                let mut tries = passphrase::Tries::default();
                loop {
                    let r =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.session(&mut schema, &mut tries)));
                    if r.is_err() {
                        log::error!("telemetry: the reader stopped unexpectedly, starting again");
                    }
                    me.st.lock().unwrap().connected = false;
                    util::sleep(RETRY_S);
                }
            })
            .ok();
    }

    pub fn live(&self) -> bool {
        let s = self.st.lock().unwrap();
        s.connected && util::now() - s.last_frame < STALE_S
    }

    /// A number that changes with each new frame.
    pub fn version(&self) -> u64 {
        self.st.lock().unwrap().version
    }

    pub fn status(&self) -> String {
        self.st.lock().unwrap().status.clone()
    }

    /// Latest message of this kind, or None if there is none or it's older than max_age.
    pub fn frame(&self, kind: &str, max_age: f64) -> Option<Msg> {
        let s = self.st.lock().unwrap();
        let (m, when) = s.frames.get(kind)?;
        if util::now() - when > max_age {
            None
        } else {
            Some(m.clone())
        }
    }

    /// Events since a given time: [(epoch, name)].
    pub fn events(&self) -> Vec<(f64, String)> {
        self.st.lock().unwrap().events.iter().cloned().collect()
    }

    fn set_status(&self, s: &str) {
        self.st.lock().unwrap().status = s.to_string();
    }

    /// The tracked contract. The game only sends it when it changes, so it's kept here.
    pub fn contract(&self) -> Option<Contract> {
        self.st.lock().unwrap().contract.clone()
    }

    /// One connection to the game, until it ends. schema: the last one used, and the build of the game it's for.
    fn session(&self, schema: &mut Option<(Schema, Build)>, tries: &mut passphrase::Tries) {
        if procs::sc_running() != Some(true) {
            self.set_status("WAITING FOR GAME");
            return;
        }
        let exe = procs::running_sc_exe();
        let build: Build = exe.as_ref().and_then(|e| Some((e.clone(), stamp(e)?)));
        if schema.as_ref().is_none_or(|(_, b)| *b != build) {
            match load_schema(exe.as_deref()) {
                Ok((s, from)) => {
                    self.st.lock().unwrap().schema_from = Some(from);
                    *schema = Some((s, build));
                }
                Err(e) => {
                    log::error!("telemetry: no usable message format ({e}), so there's no ship data");
                    self.set_status("ERROR UNKNOWN");
                    return;
                }
            }
        }
        let Some((sch, _)) = schema else { return };
        self.connect(sch, &passphrase::for_address(&self.address, &self.passphrase, exe.as_deref()), tries);
    }

    /// One call, with the first of these passphrases that hasn't been refused. If the game refuses it and there's
    /// another, the next call has that one; you're only told once they've all been refused.
    fn connect(&self, sch: &Schema, passes: &[String], tries: &mut passphrase::Tries) {
        let pass = tries.pick(passes);
        {
            let mut s = self.st.lock().unwrap();
            s.sequence = None;
            s.contract = None;
            s.version += 1;
        }
        let end = stream(
            &self.address,
            &sch.path,
            pass.as_deref(),
            &mut |data| {
                let Some(resp) = Msg::parse(&sch.pool, &sch.response, data) else { return };
                let mut s = self.st.lock().unwrap();
                if !s.connected {
                    s.connected = true;
                    s.status = "LIVE".into();
                    log::info!(
                        "telemetry stream connected ({}, schema from {})",
                        self.address,
                        s.schema_from.unwrap_or("?")
                    );
                }
                s.take(&resp, util::now());
            },
            &|| self.st.lock().unwrap().last_frame,
        );
        let (was, before) = {
            let s = self.st.lock().unwrap();
            (s.connected, s.status.clone())
        };
        let refused = pass.as_deref().filter(|_| end == End::Status(UNAUTHENTICATED) && !was);
        let another = refused.is_some_and(|p| !tries.refuse(p, passes));
        let status = match &end {
            End::Ended => "STREAM ENDED",
            End::Stalled => "NO DATA - RECONNECTING",
            End::Refused => TELEMETRY_OFF,
            // no passphrase was sent, or the game hasn't made one yet
            End::Status(UNAUTHENTICATED) if pass.is_none() => NO_PASSPHRASE,
            End::Status(UNAVAILABLE) => NO_PASSPHRASE,
            // it was let in, so it was the right one until now: a new one has been made
            End::Status(UNAUTHENTICATED) if was => "STREAM ENDED",
            End::Status(UNAUTHENTICATED) if another => &before,
            End::Status(UNAUTHENTICATED) => PASSPHRASE_REFUSED,
            // too many wrong ones: it says so for a second, whatever is sent
            End::Status(EXHAUSTED) => &before,
            End::Status(_) | End::Error(_) => "ERROR UNKNOWN",
        };
        if another {
            log::info!("telemetry: the game refused that passphrase, so another install's is next");
        }
        if status != before {
            match &end {
                End::Stalled => log::info!("telemetry stream sent nothing for {STALL_S:.0} s - reconnecting"),
                End::Status(n) => log::warn!("telemetry: the game ended the call with gRPC status {n} ({status})"),
                End::Error(e) => log::warn!("telemetry stream: {e}"),
                _ => {}
            }
        }
        self.set_status(status);
        if was {
            log::info!("telemetry stream closed");
        }
    }
}

/// Which build of the game a schema is for: (its exe, stamp), or None if Windows won't say where the exe is.
type Build = Option<(String, (u64, u64))>;

/// The game's telemetry schema, written out like a .proto file: every message, its fields and every enum. For
/// developers (SC-MFD.exe --telemetry-schema "...\Bin64\StarCitizen.exe").
pub fn describe(exe: &str) -> Result<String, String> {
    Ok(written(&pool_of(&extract(exe)?)?))
}

fn written(pool: &Pool) -> String {
    let mut out = String::new();
    let mut names: Vec<&String> = pool.services.keys().collect();
    names.sort();
    for svc in names {
        out += &format!("service {svc} {{\n");
        for m in &pool.services[svc] {
            out += &format!("  rpc {}({}) returns ({});\n", m.name, m.input, m.output);
        }
        out += "}\n\n";
    }
    let mut msgs: Vec<&String> = pool.messages.keys().collect();
    msgs.sort();
    for name in msgs {
        let m = &pool.messages[name];
        out += &format!("message {name} {{\n");
        for f in &m.fields {
            let ty = if f.type_name.is_empty() {
                proto::TYPES.get(f.ty as usize).copied().unwrap_or("?").to_string()
            } else {
                f.type_name.trim_start_matches('.').to_string()
            };
            let label = if f.label == 3 {
                "repeated "
            } else if f.presence {
                "optional "
            } else {
                ""
            };
            out += &format!("  {label}{ty} {} = {};\n", f.name, f.number);
        }
        out += "}\n\n";
    }
    let mut enums: Vec<&String> = pool.enums.keys().collect();
    enums.sort();
    for name in enums {
        out += &format!("enum {name} {{\n");
        for (v, n) in &pool.enums[name].values {
            out += &format!("  {v} = {n};\n");
        }
        out += "}\n\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn built_in() -> Schema {
        load_schema(None).unwrap().0
    }

    #[test]
    fn the_built_in_schema_reads_back_as_it_is_written() {
        let text = BUILT_IN.replace("\r\n", "\n");
        assert_eq!(written(&Pool::from_text(&text).unwrap()).trim_end(), text.trim_end());
        assert!(Pool::from_text("message .a {\n  what is this\n}").is_err());
    }

    #[test]
    fn status_is_found_in_the_trailers() {
        // RFC 7541, C.4.1: "www.example.com" isn't ours, but its neighbours are read past
        let plain = |v: &str| {
            let mut b = vec![0x88, 0x40, 11];
            b.extend_from_slice(b"grpc-status");
            b.push(v.len() as u8);
            b.extend_from_slice(v.as_bytes());
            b
        };
        assert_eq!(hpack::grpc_status(&plain("16")), Some(16));
        assert_eq!(hpack::grpc_status(&plain("0")), Some(0));
        let (name, value) = (hpack::huffman(b"grpc-status"), hpack::huffman(b"16"));
        let mut coded = vec![0x20, 0x00, 4];
        coded.extend_from_slice(b"date");
        coded.extend_from_slice(&[1, b'x', 0x40, 0x80 | name.len() as u8]);
        coded.extend_from_slice(&name);
        coded.push(0x80 | value.len() as u8);
        coded.extend_from_slice(&value);
        assert_eq!(hpack::grpc_status(&coded), Some(16));
        assert_eq!(hpack::huffman(b"302"), [0x64, 0x02], "as in RFC 7541, C.6.1");
        assert_eq!(hpack::grpc_status(&[0x40, 11, b'g']), None, "cut short");
        assert_eq!(hpack::grpc_status(&[0x88]), None);
    }

    /// A game that answers one call. ok: the passphrase it wants. Returns its address.
    fn game(ok: &'static str, messages: Vec<Vec<u8>>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut b = [0u8; 4096];
            let bearer = format!("Bearer {ok}");
            // the request ends with an empty message's DATA frame
            while !got.ends_with(&[0, 0, 5, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0]) {
                let n = s.read(&mut b).unwrap();
                got.extend_from_slice(&b[..n]);
            }
            let let_in = got.windows(bearer.len()).any(|w| w == bearer.as_bytes());
            let mut out = Vec::new();
            frame(&mut out, 4, 0, 0, &[]);
            if let_in {
                frame(&mut out, 1, 0x4, 1, &[0x88]);
                for m in &messages {
                    let mut p = vec![0];
                    p.extend_from_slice(&(m.len() as u32).to_be_bytes());
                    p.extend_from_slice(m);
                    // split across two frames, as a big message can be
                    let (a, z) = p.split_at(p.len() / 2);
                    frame(&mut out, 0, 0, 1, a);
                    frame(&mut out, 0, 0, 1, z);
                }
            }
            let mut t = vec![0x40, 11];
            t.extend_from_slice(b"grpc-status");
            let code = if let_in { "0" } else { "16" };
            t.push(code.len() as u8);
            t.extend_from_slice(code.as_bytes());
            // in two pieces: HEADERS, then CONTINUATION
            frame(&mut out, 1, 0x1, 1, &t[..5]);
            frame(&mut out, 9, 0x4, 1, &t[5..]);
            s.write_all(&out).unwrap();
            // until the caller hangs up: closing with something unread would reset the connection
            while s.read(&mut b).is_ok_and(|n| n > 0) {}
        });
        address
    }

    #[test]
    fn the_passphrase_opens_the_stream() {
        let path = built_in().path;
        let call = |pass: Option<&str>| {
            let mut got = Vec::new();
            let address = game("open sesame", vec![vec![1, 2, 3], vec![4]]);
            let end = stream(&address, &path, pass, &mut |m| got.push(m), &|| 0.0);
            (end, got)
        };
        assert_eq!(call(Some("open sesame")), (End::Ended, vec![vec![1, 2, 3], vec![4]]));
        assert_eq!(call(Some("wrong")), (End::Status(UNAUTHENTICATED), vec![]));
        assert_eq!(call(None), (End::Status(UNAUTHENTICATED), vec![]));
    }

    #[test]
    fn a_refused_passphrase_gives_the_next_one_its_turn() {
        let sch = built_in();
        let passes = ["ptu", "live"].map(String::from);
        let mut tries = passphrase::Tries::default();
        let mut call = |wants: &'static str| {
            let t = GameTelemetry::new(&game(wants, vec![len(1, &[8, 1])]), "");
            t.connect(&sch, &passes, &mut tries);
            let connected = t.st.lock().unwrap().connected;
            (t.status(), connected)
        };
        let waiting = || ("WAITING FOR GAME".to_string(), false);
        let let_in = || ("STREAM ENDED".to_string(), true);
        assert_eq!(call("live"), waiting(), "ptu's is refused, and nothing's said yet");
        assert_eq!(call("live"), let_in(), "live's is next");
        assert_eq!(call("live"), let_in(), "and it's kept");
        assert_eq!(call("ptu"), (PASSPHRASE_REFUSED.to_string(), false), "the other game: both have been refused");
        assert_eq!(call("ptu"), let_in(), "so it starts again");
    }

    fn len(num: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![num << 3 | 2, body.len() as u8];
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn a_frame_is_a_snapshot_but_the_contract_is_kept() {
        let sch = built_in();
        let mut s = State::default();
        let mut send = |sequence: u8, parts: Vec<u8>, now: f64| {
            let mut m = len(1, &[8, sequence]);
            m.extend(parts);
            s.take(&Msg::parse(&sch.pool, &sch.response, m).unwrap(), now);
            (s.frames.contains_key("vehicle"), s.contract.as_ref().map(|c| (c.title.clone(), c.done)), s.last_frame)
        };
        // actor.state.tracked_contract: revision 1, with its details, then without them
        let contract = |details: &[u8]| {
            let mut c = vec![8, 1];
            c.extend_from_slice(details);
            len(6, &len(2, &len(7, &c)))
        };
        let mut details = len(2, b"Haul");
        details.extend([40, 3]); // objectives_completed = 3
        let full = [contract(&len(2, &details)), len(3, &[])].concat();
        let haul = Some(("Haul".to_string(), 3));
        assert_eq!(send(1, full, 1.0), (true, haul.clone(), 1.0));
        assert_eq!(send(2, contract(&[]), 2.0), (false, haul.clone(), 2.0), "you left the ship");
        assert_eq!(send(2, vec![], 3.0), (false, haul, 2.0), "the same frame again isn't news");
        assert_eq!(send(3, len(6, &len(2, &[])), 4.0), (false, None, 4.0), "nothing tracked any more");
    }
}
