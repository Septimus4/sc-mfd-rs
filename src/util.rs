//! Small things everything uses: where the app's files are, writing files all at once, JSON helpers, time.
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Json = Value;
pub type Obj = Map<String, Value>;

/// Waits between tries when another program has a file open.
pub const RETRY_S: [f64; 7] = [0.02, 0.04, 0.08, 0.15, 0.3, 0.6, 1.2];

/// The folder SC-MFD.exe is in.
pub fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .map(|p| strip_verbatim(&p))
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// Everything that's yours (settings and panels) is in one folder: my-setup, next to the app. If SC-MFD.exe is
/// somewhere it can't write, such as Program Files, it's in your own app data instead.
pub fn data() -> &'static Path {
    static DATA: OnceLock<PathBuf> = OnceLock::new();
    DATA.get_or_init(|| {
        if let Ok(over) = std::env::var("SCMFD_DATA") {
            if !over.is_empty() {
                return PathBuf::from(over);
            }
        }
        let here = root().join("my-setup");
        if here.is_dir() && can_write(&here) {
            return here;
        }
        if std::fs::create_dir_all(&here).is_ok() && can_write(&here) {
            return here;
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("SC MFD").join("my-setup")
    })
}

fn can_write(dir: &Path) -> bool {
    let probe = dir.join(".can-write");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

pub fn is_permission(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32) | Some(33) | Some(5))
}

/// Do something with a file. If another program is using it for a moment, try again.
pub fn retry<T>(waits: &[f64], mut work: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for w in waits {
        match work() {
            Err(e) if is_permission(&e) => std::thread::sleep(Duration::from_secs_f64(*w)),
            other => return other,
        }
    }
    work()
}

/// Replace a file all at once, so it's never half written.
pub fn write_bytes_atomic(path: &Path, data: &[u8], waits: &[f64]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{stem}.{}.tmp", std::process::id()));
    let result = (|| {
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(data)?;
            // on the disk before it takes the old one's place: a power cut can't leave an empty file
            f.sync_all()?;
        }
        retry(waits, || std::fs::rename(&tmp, path))
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

pub fn write_json(path: &Path, data: &Json) -> std::io::Result<()> {
    write_json_waits(path, data, &RETRY_S)
}

pub fn write_json_waits(path: &Path, data: &Json, waits: &[f64]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(data).unwrap_or_else(|_| "{}".into());
    write_bytes_atomic(path, text.as_bytes(), waits)
}

pub fn read_json(path: &Path) -> Option<Json> {
    let raw = std::fs::read(path).ok()?;
    serde_json::from_slice(&raw).ok()
}

// ---- JSON helpers -------------------------------------------------------------------------------------------

pub fn obj() -> Json {
    Value::Object(Map::new())
}

/// A number, as Python sees one: not a bool, and finite.
pub fn is_num(v: &Json) -> bool {
    v.as_f64().map(|f| f.is_finite()).unwrap_or(false) && !v.is_boolean()
}

pub fn num(v: &Json) -> Option<f64> {
    if is_num(v) {
        v.as_f64()
    } else {
        None
    }
}

/// Follow a path of keys. Missing parts give Null.
pub fn at<'a>(v: &'a Json, path: &[&str]) -> &'a Json {
    static NULL: Json = Value::Null;
    let mut cur = v;
    for k in path {
        match cur.get(*k) {
            Some(x) => cur = x,
            None => return &NULL,
        }
    }
    cur
}

pub fn f(v: &Json, path: &[&str], default: f64) -> f64 {
    num(at(v, path)).unwrap_or(default)
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Json) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub fn jnum(x: f64) -> Json {
    serde_json::Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

// ---- time ------------------------------------------------------------------------------------------------------

/// Seconds since 1970, like Python's time.time().
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Seconds since the app started, like time.monotonic().
pub fn mono() -> f64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() + 1000.0
}

pub fn sleep(s: f64) {
    if s > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(s));
    }
}

/// Local time now: (year, month, day, hour, minute, second, weekday 0=Monday).
pub fn local_now() -> (i32, u32, u32, u32, u32, u32, u32) {
    unsafe {
        let mut t = std::mem::zeroed::<windows_sys::Win32::Foundation::SYSTEMTIME>();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        let wd = (t.wDayOfWeek as u32 + 6) % 7;
        (t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32, t.wSecond as u32, wd)
    }
}

/// Days from 1970-01-01 to a date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parse an ISO 8601 time like 2026-11-12T15:01:40.977-04:00 (or ...Z) to epoch seconds.
pub fn parse_iso(text: &str) -> Option<f64> {
    let t = text.trim();
    let (date, rest) = t.split_once(['T', ' '])?;
    let mut dp = date.split('-');
    let y: i64 = dp.next()?.parse().ok()?;
    let mo: i64 = dp.next()?.parse().ok()?;
    let d: i64 = dp.next()?.parse().ok()?;
    let (clock, offset) = if let Some(c) = rest.strip_suffix('Z') {
        (c, 0i64)
    } else if let Some(i) = rest.rfind(['+', '-']) {
        let (c, off) = rest.split_at(i);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let off = &off[1..];
        let (oh, om) = off.split_once(':').unwrap_or((&off[..off.len().min(2)], off.get(2..).unwrap_or("0")));
        let oh: i64 = oh.parse().ok()?;
        let om: i64 = if om.is_empty() { 0 } else { om.parse().ok()? };
        (c, sign * (oh * 3600 + om * 60))
    } else {
        (rest, 0)
    };
    let mut cp = clock.split(':');
    let h: i64 = cp.next()?.parse().ok()?;
    let mi: i64 = cp.next().unwrap_or("0").parse().ok()?;
    let sec: f64 = cp.next().unwrap_or("0").parse().ok()?;
    let days = days_from_civil(y, mo, d);
    Some((days * 86400 + h * 3600 + mi * 60 - offset) as f64 + sec)
}

/// The local UTC offset in seconds right now.
pub fn utc_offset() -> i64 {
    unsafe {
        use windows_sys::Win32::System::Time::*;
        let mut tz = std::mem::zeroed::<TIME_ZONE_INFORMATION>();
        let r = GetTimeZoneInformation(&mut tz);
        let mut bias = tz.Bias;
        if r == 2 {
            bias += tz.DaylightBias;
        } else if r == 1 {
            bias += tz.StandardBias;
        }
        -(bias as i64) * 60
    }
}

/// Epoch seconds -> local (hour, minute, second).
pub fn local_hms(epoch: f64) -> (u32, u32, u32) {
    let t = (epoch as i64 + utc_offset()).rem_euclid(86400);
    ((t / 3600) as u32, ((t / 60) % 60) as u32, (t % 60) as u32)
}

/// Random bytes from Windows.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    unsafe {
        windows_sys::Win32::Security::Cryptography::BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            n as u32,
            windows_sys::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        );
    }
    buf
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Python's round(): halves go to the even number.
pub fn pyround(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        2.0 * (x / 2.0).round()
    } else {
        r
    }
}

/// Like Python's str.title() on simple text.
pub fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_alpha = false;
    for ch in s.chars() {
        if ch.is_alphabetic() {
            if prev_alpha {
                out.extend(ch.to_lowercase());
            } else {
                out.extend(ch.to_uppercase());
            }
            prev_alpha = true;
        } else {
            out.push(ch);
            prev_alpha = false;
        }
    }
    out
}

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1")) {
        return;
    }
    let (verb, u) = (wide("open"), wide(url));
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            u.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("scmfd-atomic-test-{}", std::process::id()));
        let path = dir.join("sub").join("config.json");
        write_bytes_atomic(&path, b"first", &[]).unwrap();
        write_bytes_atomic(&path, b"second", &[]).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let left: Vec<_> =
            std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "no temporary file left behind: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rounding_is_pythons() {
        // half to even: levels and positions have always been rounded this way, so saved setups come out the same
        assert_eq!(pyround(0.5), 0.0);
        assert_eq!(pyround(1.5), 2.0);
        assert_eq!(pyround(2.5), 2.0);
        assert_eq!(pyround(-1.5), -2.0);
        assert_eq!(pyround(2.4), 2.0);
    }
}
