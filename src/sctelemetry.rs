//! Client for Star Citizen's local telemetry stream (gRPC on 127.0.0.1:2942).
//!
//! The game serves sc.game.telemetry.v1.GameTelemetryService/TelemetryStream when telemetry is enabled
//! (GRPC_CLIENT_SERVER_ENABLED=true). This only ever calls that read-only stream, over a tiny HTTP/2 client of its
//! own. The message layout comes from the game exe itself (see read_schema), so it follows patches.
use crate::proto::{self, Msg, Pool};
use crate::{procs, util};
use base64::Engine;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PACKAGE: &str = "sc.game.telemetry.v1";
pub const FILES: [&str; 2] = ["sc/game/telemetry/v1/types.proto", "sc/game/telemetry/v1/api.proto"];
pub const FRAMES: [&str; 5] = ["vehicle", "weapons", "actor", "force_feedback", "turret"];
pub const STALE_S: f64 = 5.0;
pub const STALL_S: f64 = 15.0;
const RETRY_S: f64 = 3.0;
const SCHEMA_RETRY_S: f64 = 300.0;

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

/// Schema blobs for this game build: from the exe (cached), else the last cache. Returns (blobs, where_from).
pub fn load_schema(exe: Option<&str>) -> Result<(HashMap<String, Vec<u8>>, &'static str), String> {
    let cache = util::read_json(&schema_cache()).unwrap_or(json!({}));
    let decode = |c: &serde_json::Value| -> Option<HashMap<String, Vec<u8>>> {
        let files = c.get("files")?.as_object()?;
        let mut out = HashMap::new();
        for (n, b) in files {
            out.insert(n.clone(), base64::engine::general_purpose::STANDARD.decode(b.as_str()?).ok()?);
        }
        Some(out)
    };
    if let Some(exe) = exe.filter(|e| std::path::Path::new(e).exists()) {
        let meta = std::fs::metadata(exe).map_err(|e| e.to_string())?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = json!({"exe": exe, "size": meta.len(), "mtime": mtime});
        if ["exe", "size", "mtime"].iter().all(|k| cache.get(*k) == key.get(*k)) {
            if let Some(d) = decode(&cache) {
                return Ok((d, "cache"));
            }
        }
        match extract(exe) {
            Err(e) => log::warn!("could not read the schema from the game ({e}); using a stored copy"),
            Ok(blobs) => {
                log::info!("read telemetry schema from {exe}");
                let mut c = key.clone();
                let files: serde_json::Map<String, serde_json::Value> = blobs
                    .iter()
                    .map(|(n, b)| (n.clone(), json!(base64::engine::general_purpose::STANDARD.encode(b))))
                    .collect();
                c["files"] = serde_json::Value::Object(files);
                if let Err(e) = util::write_json(&schema_cache(), &c) {
                    log::warn!("couldn't keep a copy of the telemetry schema: {e}");
                }
                return Ok((blobs, "game"));
            }
        }
    }
    if let Some(d) = decode(&cache) {
        return Ok((d, "cache"));
    }
    Err("telemetry needs Star Citizen's own files, and they couldn't be read".into())
}

pub struct Schema {
    pub pool: Arc<Pool>,
    pub response: String,
    pub path: String,
}

pub fn build(blobs: &HashMap<String, Vec<u8>>) -> Result<Schema, String> {
    let mut pool = Pool::default();
    for name in FILES {
        pool.add_file(blobs.get(name).ok_or("schema file missing")?)?;
    }
    let svc = format!("{PACKAGE}.GameTelemetryService");
    let methods = pool.services.get(&svc).ok_or("GameTelemetryService not found")?;
    let stream = methods.iter().find(|m| m.name == "TelemetryStream").ok_or("TelemetryStream not found")?;
    Ok(Schema { response: stream.output.clone(), path: format!("/{svc}/TelemetryStream"), pool: Arc::new(pool) })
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

pub enum End {
    Ended,
    Stalled,
    Refused,
    Error(String),
}

/// Open the stream and hand each message to `each`. Returns how it ended.
fn stream(address: &str, path: &str, each: &mut dyn FnMut(Vec<u8>), last_frame: &dyn Fn() -> f64) -> End {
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
    frame(&mut out, 1, 0x4, 1, &h);
    frame(&mut out, 0, 0x1, 1, &[0, 0, 0, 0, 0]); // the empty request, and the end of ours
    if let Err(e) = sock.write_all(&out) {
        return End::Error(e.to_string());
    }
    let started = util::now();
    let mut buf: Vec<u8> = Vec::new();
    let mut msgbuf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 65536];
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
                    if n > 0 {
                        frame(&mut reply, 8, 0, 0, &(n as u32).to_be_bytes());
                        if flags & 0x1 == 0 {
                            frame(&mut reply, 8, 0, sid, &(n as u32).to_be_bytes());
                        }
                    }
                    if sid == 1 && flags & 0x1 != 0 {
                        return End::Ended;
                    }
                }
                1 | 9 => {
                    if sid == 1 && flags & 0x1 != 0 {
                        return End::Ended;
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

#[derive(Default)]
struct State {
    connected: bool,
    status: String,
    schema_from: Option<&'static str>,
    last_frame: f64,
    frames_seen: u64,
    events: VecDeque<(f64, String)>,
    frames: HashMap<&'static str, (Msg, f64)>,
}

pub struct GameTelemetry {
    pub address: String,
    st: Mutex<State>,
}

impl GameTelemetry {
    pub fn new(address: &str) -> Arc<Self> {
        Arc::new(GameTelemetry {
            address: address.to_string(),
            st: Mutex::new(State { status: "WAITING FOR GAME".into(), ..Default::default() }),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || {
                let mut schema: Option<(Schema, String)> = None;
                let mut failed: Option<((String, u64, u128), f64)> = None;
                loop {
                    let r =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.session(&mut schema, &mut failed)));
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

    fn session(&self, schema: &mut Option<(Schema, String)>, failed: &mut Option<((String, u64, u128), f64)>) {
        let Some(exe) = procs::running_sc_exe() else {
            self.set_status("WAITING FOR GAME");
            return;
        };
        if schema.as_ref().map(|(_, e)| e != &exe).unwrap_or(true) {
            let stamp = std::fs::metadata(&exe)
                .map(|m| {
                    let t = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    (exe.clone(), m.len(), t)
                })
                .unwrap_or((exe.clone(), 0, 0));
            if let Some((s, when)) = failed.as_ref() {
                if *s == stamp && util::mono() - when < SCHEMA_RETRY_S {
                    self.set_status("CAN'T READ GAME FILES");
                    return;
                }
            }
            match load_schema(Some(&exe)).and_then(|(blobs, from)| build(&blobs).map(|s| (s, from))) {
                Ok((s, from)) => {
                    self.st.lock().unwrap().schema_from = Some(from);
                    *schema = Some((s, exe.clone()));
                    *failed = None;
                }
                Err(e) => {
                    *schema = None;
                    *failed = Some((stamp, util::mono()));
                    log::error!("telemetry: the game's message format couldn't be read from {exe} ({e}), so there's no ship data. \
                        It's tried again when the game is updated, and every {} minutes", SCHEMA_RETRY_S as u64 / 60);
                    self.set_status("CAN'T READ GAME FILES");
                    return;
                }
            }
        }
        let (sch, _) = schema.as_ref().unwrap();
        let pool = sch.pool.clone();
        let response = sch.response.clone();
        let end = stream(
            &self.address,
            &sch.path,
            &mut |data| {
                let Some(resp) = Msg::parse(&pool, &response, data) else { return };
                let now = util::now();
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
                for kind in FRAMES {
                    if resp.has_field_named(kind) && resp.has(kind) {
                        s.frames.insert(kind, (resp.msg(kind), now));
                    }
                }
                if resp.has_field_named("events") && resp.has("events") {
                    for ev in resp.msg("events").msgs("events") {
                        let (name, _) = ev.enum_value("type");
                        let n = name
                            .map(|n| n.replace("GAME_EVENT_TYPE_", ""))
                            .unwrap_or_else(|| ev.i64("type").to_string());
                        if s.events.len() == 20 {
                            s.events.pop_front();
                        }
                        s.events.push_back((now, n));
                    }
                }
                s.last_frame = now;
                s.frames_seen += 1;
            },
            &|| self.st.lock().unwrap().last_frame,
        );
        let was = self.st.lock().unwrap().connected;
        match end {
            End::Ended => self.set_status("STREAM ENDED"),
            End::Stalled => {
                self.set_status("NO DATA - RECONNECTING");
                log::info!("telemetry stream sent nothing for {STALL_S:.0} s - reconnecting");
            }
            End::Refused => self.set_status("TELEMETRY OFF IN GAME"),
            End::Error(e) => {
                log::warn!("telemetry stream: {e}");
                self.set_status("ERROR UNKNOWN");
            }
        }
        if was {
            log::info!("telemetry stream closed");
        }
    }
}

/// The game's telemetry schema, written out like a .proto file: every message, its fields and every enum. For
/// developers (SC-MFD.exe --telemetry-schema "...\Bin64\StarCitizen.exe").
pub fn describe(exe: &str) -> Result<String, String> {
    let blobs = extract(exe)?;
    let mut pool = Pool::default();
    for name in FILES {
        pool.add_file(blobs.get(name).ok_or("schema file missing")?)?;
    }
    const TYPES: [&str; 19] = [
        "?", "double", "float", "int64", "uint64", "int32", "fixed64", "fixed32", "bool", "string", "group", "message",
        "bytes", "uint32", "enum", "sfixed32", "sfixed64", "sint32", "sint64",
    ];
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
                TYPES.get(f.ty as usize).copied().unwrap_or("?").to_string()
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
    Ok(out)
}
