//! Send key presses to the game as hardware scan codes (Windows SendInput).
//!
//! Star Citizen reads raw keyboard input, so keys are sent by scan code rather than virtual-key code, and each key is
//! held briefly so the game sees it. A combo such as "ralt+l" presses the keys in order, holds, then releases them in
//! reverse. Sending runs on a worker thread so the display never stalls.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Key = (u16, bool);

pub const SCAN: &[(&str, Key)] = &[
    ("esc", (0x01, false)),
    ("1", (0x02, false)),
    ("2", (0x03, false)),
    ("3", (0x04, false)),
    ("4", (0x05, false)),
    ("5", (0x06, false)),
    ("6", (0x07, false)),
    ("7", (0x08, false)),
    ("8", (0x09, false)),
    ("9", (0x0A, false)),
    ("0", (0x0B, false)),
    ("minus", (0x0C, false)),
    ("equals", (0x0D, false)),
    ("backspace", (0x0E, false)),
    ("tab", (0x0F, false)),
    ("q", (0x10, false)),
    ("w", (0x11, false)),
    ("e", (0x12, false)),
    ("r", (0x13, false)),
    ("t", (0x14, false)),
    ("y", (0x15, false)),
    ("u", (0x16, false)),
    ("i", (0x17, false)),
    ("o", (0x18, false)),
    ("p", (0x19, false)),
    ("lbracket", (0x1A, false)),
    ("rbracket", (0x1B, false)),
    ("enter", (0x1C, false)),
    ("lctrl", (0x1D, false)),
    ("a", (0x1E, false)),
    ("s", (0x1F, false)),
    ("d", (0x20, false)),
    ("f", (0x21, false)),
    ("g", (0x22, false)),
    ("h", (0x23, false)),
    ("j", (0x24, false)),
    ("k", (0x25, false)),
    ("l", (0x26, false)),
    ("semicolon", (0x27, false)),
    ("apostrophe", (0x28, false)),
    ("grave", (0x29, false)),
    ("lshift", (0x2A, false)),
    ("backslash", (0x2B, false)),
    ("z", (0x2C, false)),
    ("x", (0x2D, false)),
    ("c", (0x2E, false)),
    ("v", (0x2F, false)),
    ("b", (0x30, false)),
    ("n", (0x31, false)),
    ("m", (0x32, false)),
    ("comma", (0x33, false)),
    ("period", (0x34, false)),
    ("slash", (0x35, false)),
    ("rshift", (0x36, false)),
    ("np_multiply", (0x37, false)),
    ("lalt", (0x38, false)),
    ("space", (0x39, false)),
    ("capslock", (0x3A, false)),
    ("f1", (0x3B, false)),
    ("f2", (0x3C, false)),
    ("f3", (0x3D, false)),
    ("f4", (0x3E, false)),
    ("f5", (0x3F, false)),
    ("f6", (0x40, false)),
    ("f7", (0x41, false)),
    ("f8", (0x42, false)),
    ("f9", (0x43, false)),
    ("f10", (0x44, false)),
    ("f11", (0x57, false)),
    ("f12", (0x58, false)),
    ("np7", (0x47, false)),
    ("np8", (0x48, false)),
    ("np9", (0x49, false)),
    ("np_minus", (0x4A, false)),
    ("np4", (0x4B, false)),
    ("np5", (0x4C, false)),
    ("np6", (0x4D, false)),
    ("np_plus", (0x4E, false)),
    ("np1", (0x4F, false)),
    ("np2", (0x50, false)),
    ("np3", (0x51, false)),
    ("np0", (0x52, false)),
    ("np_period", (0x53, false)),
    ("ralt", (0x38, true)),
    ("rctrl", (0x1D, true)),
    ("np_enter", (0x1C, true)),
    ("np_divide", (0x35, true)),
    ("insert", (0x52, true)),
    ("delete", (0x53, true)),
    ("home", (0x47, true)),
    ("end", (0x4F, true)),
    ("pageup", (0x49, true)),
    ("pagedown", (0x51, true)),
    ("up", (0x48, true)),
    ("down", (0x50, true)),
    ("left", (0x4B, true)),
    ("right", (0x4D, true)),
];

pub const ALIASES: &[(&str, &str)] = &[
    (".", "period"),
    (",", "comma"),
    ("/", "slash"),
    (";", "semicolon"),
    ("'", "apostrophe"),
    ("-", "minus"),
    ("=", "equals"),
    ("[", "lbracket"),
    ("]", "rbracket"),
    ("\\", "backslash"),
    ("`", "grave"),
    ("alt", "lalt"),
    ("ctrl", "lctrl"),
    ("shift", "lshift"),
    ("return", "enter"),
    ("escape", "esc"),
    ("del", "delete"),
    ("ins", "insert"),
    ("pgup", "pageup"),
    ("pgdn", "pagedown"),
    ("altgr", "ralt"),
];

pub fn scan(name: &str) -> Option<Key> {
    SCAN.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

pub fn alias(name: &str) -> &str {
    ALIASES.iter().find(|(a, _)| *a == name).map(|(_, n)| *n).unwrap_or(name)
}

pub fn name_of(key: Key) -> &'static str {
    SCAN.iter().find(|(_, k)| *k == key).map(|(n, _)| *n).unwrap_or("?")
}

/// "ralt+l" -> [(0x38, true), (0x26, false)]. Err for unknown keys.
pub fn parse(combo: &str) -> Result<Vec<Key>, String> {
    let c: String = combo.to_lowercase().replace(' ', "");
    let mut keys = Vec::new();
    for part in c.split('+') {
        if part.is_empty() {
            return Err(format!("empty key in '{combo}'"));
        }
        let name = alias(part);
        match scan(name) {
            Some(k) => keys.push(k),
            None => return Err(format!("unknown key '{part}' in '{combo}'")),
        }
    }
    Ok(keys)
}

/// "ralt+l" -> "RALT+L" for display.
pub fn pretty(combo: &str) -> String {
    combo.to_lowercase().replace(' ', "").split('+').map(alias).collect::<Vec<_>>().join("+").to_uppercase()
}

fn key_event(scan: u16, extended: bool, up: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let mut inp: INPUT = std::mem::zeroed();
        inp.r#type = INPUT_KEYBOARD;
        let mut flags = KEYEVENTF_SCANCODE;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        inp.Anonymous.ki = KEYBDINPUT { wVk: 0, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        let sent = SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32);
        if sent != 1 {
            log::warn!(
                "SendInput was blocked (error {}). Is the game running as administrator?",
                windows_sys::Win32::Foundation::GetLastError()
            );
        }
        sent == 1
    }
}

/// File name of the program owning the active window, lower case ("" if unknown).
pub fn foreground_exe() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return String::new();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        crate::procs::exe_of_pid(pid).map(|p| file_name(&p).to_lowercase()).unwrap_or_default()
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Something that can send keys: the real sender, or the editor preview's recorder.
pub trait Keys: Send {
    fn send(&mut self, keys: &[Key]);
    fn hold(&mut self, keys: &[Key], ok: Option<Box<dyn Fn() -> bool + Send>>);
    fn release(&mut self);
    fn close(&mut self, timeout: f64);
    /// What a recorder wrote down since last asked (the real sender never records).
    fn take_events(&mut self) -> Vec<(&'static str, Vec<Key>)> {
        Vec::new()
    }
    fn clear_events(&mut self) {}
}

enum Job {
    Play(Vec<Key>, Option<Arc<AtomicBool>>, Option<Box<dyn Fn() -> bool + Send>>),
    Stop,
}

/// Queues combos and plays them on a worker thread. At most one combo is ever held down, and anything new lets go of
/// it first. Otherwise a held Left Alt would turn the next key into a different command.
pub struct KeySender {
    tap: f64,
    gap: f64,
    max_hold: f64,
    tx: Option<Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    held: Option<Arc<AtomicBool>>,
}

impl KeySender {
    pub fn new(hold_ms: f64, gap_ms: f64, max_hold_s: f64) -> Self {
        KeySender {
            tap: hold_ms / 1000.0,
            gap: gap_ms / 1000.0,
            max_hold: max_hold_s,
            tx: None,
            thread: None,
            held: None,
        }
    }

    fn put(&mut self, keys: Vec<Key>, end: Option<Arc<AtomicBool>>, ok: Option<Box<dyn Fn() -> bool + Send>>) {
        if self.tx.is_none() {
            let (tx, rx) = channel::<Job>();
            let (tap, gap, max_hold) = (self.tap, self.gap, self.max_hold);
            self.thread = Some(
                std::thread::Builder::new()
                    .name("keys".into())
                    .spawn(move || {
                        while let Ok(job) = rx.recv() {
                            match job {
                                Job::Stop => return,
                                Job::Play(keys, end, ok) => {
                                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        play(&keys, end, ok, tap, gap, max_hold)
                                    }));
                                    if r.is_err() {
                                        log::error!("sending keys failed");
                                    }
                                }
                            }
                        }
                    })
                    .expect("keys thread"),
            );
            self.tx = Some(tx);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job::Play(keys, end, ok));
        }
    }
}

fn play(
    keys: &[Key],
    end: Option<Arc<AtomicBool>>,
    ok: Option<Box<dyn Fn() -> bool + Send>>,
    tap: f64,
    gap: f64,
    max_hold: f64,
) {
    struct Release<'a>(Vec<Key>, f64, std::marker::PhantomData<&'a ()>);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            for &(scan, ext) in self.0.iter().rev() {
                key_event(scan, ext, true);
                std::thread::sleep(Duration::from_secs_f64(self.1));
            }
        }
    }
    let mut down = Release(Vec::new(), gap, std::marker::PhantomData);
    for &(scan, ext) in keys {
        down.0.push((scan, ext));
        key_event(scan, ext, false);
        std::thread::sleep(Duration::from_secs_f64(gap));
    }
    std::thread::sleep(Duration::from_secs_f64(tap));
    if let Some(end) = end {
        let stop = Instant::now() + Duration::from_secs_f64(max_hold);
        while Instant::now() < stop && !end.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
            if end.load(Ordering::SeqCst) {
                break;
            }
            if let Some(ok) = &ok {
                if !ok() {
                    break;
                }
            }
        }
    }
}

/// A key held down when the app stops (even by a crash) is let go: Windows wouldn't, and the game would see it held.
impl Drop for KeySender {
    fn drop(&mut self) {
        self.close(1.0);
    }
}

impl Keys for KeySender {
    fn send(&mut self, keys: &[Key]) {
        self.release();
        self.put(keys.to_vec(), None, None);
    }

    fn hold(&mut self, keys: &[Key], ok: Option<Box<dyn Fn() -> bool + Send>>) {
        self.release();
        let end = Arc::new(AtomicBool::new(false));
        self.held = Some(end.clone());
        self.put(keys.to_vec(), Some(end), ok);
    }

    fn release(&mut self) {
        if let Some(h) = self.held.take() {
            h.store(true, Ordering::SeqCst);
        }
    }

    fn close(&mut self, timeout: f64) {
        self.release();
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Stop);
        }
        if let Some(t) = self.thread.take() {
            let until = Instant::now() + Duration::from_secs_f64(timeout);
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Stands in for the key sender in the editor's preview. It writes down what it's asked to send, and nothing is sent.
#[derive(Default)]
pub struct Recorder {
    pub events: Vec<(&'static str, Vec<Key>)>,
    pub held: Vec<Key>,
}

impl Keys for Recorder {
    fn send(&mut self, keys: &[Key]) {
        self.events.push(("sends", keys.to_vec()));
    }
    fn hold(&mut self, keys: &[Key], _ok: Option<Box<dyn Fn() -> bool + Send>>) {
        self.held = keys.to_vec();
        self.events.push(("holds", keys.to_vec()));
    }
    fn release(&mut self) {
        let h = std::mem::take(&mut self.held);
        self.events.push(("lets go of", h));
    }
    fn close(&mut self, _timeout: f64) {}
    fn take_events(&mut self) -> Vec<(&'static str, Vec<Key>)> {
        std::mem::take(&mut self.events)
    }
    fn clear_events(&mut self) {
        self.events.clear();
    }
}

/// One key sender shared by every MFD, so a combo from one MFD can never land in the middle of another's: they all
/// go through the same queue and the same worker thread. Only the first MFD's copy (the owner) closes it.
pub struct SharedKeys {
    inner: Arc<std::sync::Mutex<KeySender>>,
    owner: bool,
}

impl SharedKeys {
    pub fn new(sender: KeySender) -> Self {
        SharedKeys { inner: Arc::new(std::sync::Mutex::new(sender)), owner: true }
    }

    /// Another MFD's handle on the same sender.
    pub fn share(&self) -> SharedKeys {
        SharedKeys { inner: self.inner.clone(), owner: false }
    }

    fn with<R>(&self, f: impl FnOnce(&mut KeySender) -> R) -> R {
        let mut k = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut k)
    }
}

impl Keys for SharedKeys {
    fn send(&mut self, keys: &[Key]) {
        self.with(|k| k.send(keys));
    }

    fn hold(&mut self, keys: &[Key], ok: Option<Box<dyn Fn() -> bool + Send>>) {
        self.with(|k| k.hold(keys, ok));
    }

    fn release(&mut self) {
        self.with(|k| k.release());
    }

    fn close(&mut self, timeout: f64) {
        if self.owner {
            self.with(|k| k.close(timeout));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        assert_eq!(parse("RAlt + L").unwrap(), vec![(0x38, true), (0x26, false)]);
        assert!(parse("ralt+").is_err());
        assert!(parse("hyper").is_err());
        assert_eq!(pretty("alt+."), "LALT+PERIOD");
    }
}
