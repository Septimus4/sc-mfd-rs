//! Show on MFD: the MFD shows the editor's live preview.
//!
//! The app only gets pictures from the editor, never a panel, so unsaved changes can't affect the code that sends
//! keys. While the preview is on the MFD, the MFD's buttons are passed to the editor and the app sends nothing to the
//! game. The app decides whether the preview can be shown. If the editor closes, stops answering or sends something that
//! isn't a picture, the MFD goes straight back to its own page.
//!
//! The editor's Settings tab uses the same connection. The app sends what its settings are, and the editor sends the
//! ones you choose, as the same commands the tray menu uses. The app checks each one again before using it.
use crate::util::{self, Json};
use serde_json::json;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const LOOK_S: f64 = 1.0;
const ANSWER_S: u64 = 4;
const MAX_SIZE: usize = 2048;
pub const COMMANDS: [&str; 33] = [
    "auto",
    "power-down",
    "off_after",
    "wake",
    "backlight",
    "lights",
    "flash",
    "alert-test",
    "animation",
    "play-animation",
    "sound",
    "sound-volume",
    "sound-test",
    "startup",
    "gamelog",
    "telemetry-on",
    "signal-lost",
    "effect",
    "auto-panels",
    "ships",
    "ships-update",
    "update-check",
    "check-update",
    "hangar-update",
    "alert-hit",
    "alert-missile",
    "link-style",
    "link-demo",
    "clock",
    "mcdu",
    "ufc",
    "ecam",
    "fcu",
];
const MAX_COMMANDS: usize = 20;
const MAX_COMMAND: usize = 600;

/// Is this something the Settings tab may ask for?
pub fn usable(command: &str) -> bool {
    command.chars().count() <= MAX_COMMAND
        && command.chars().all(|c| !c.is_control())
        && COMMANDS.contains(&command.split(':').next().unwrap_or(""))
}

pub type Picture = (u64, usize, Arc<Vec<u8>>);

struct State {
    showing: bool,
    picture: Option<Picture>,
    address: Option<(u16, String)>,
    blocked: String,
}

pub struct Mirror {
    where_: PathBuf,
    st: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    out: Sender<Option<(String, Json)>>,
    out_rx: Mutex<Option<Receiver<Option<(String, Json)>>>>,
    commands_tx: Sender<String>,
    commands_rx: Receiver<String>,
    found: Arc<AtomicU64>,
}

fn find(path: &PathBuf) -> Option<(u16, String)> {
    let data: Json = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let port = data["port"].as_u64()?;
    let key = data["key"].as_str()?.to_string();
    if port > 0 && port < 65536 && key.chars().all(|c| c.is_ascii() && !c.is_control()) {
        Some((port as u16, key))
    } else {
        None
    }
}

impl Mirror {
    pub fn new() -> Mirror {
        let (tx, rx) = channel();
        let (ctx, crx) = channel();
        Mirror {
            where_: util::data().join("editor.json"),
            st: Arc::new(Mutex::new(State {
                showing: false,
                picture: None,
                address: None,
                blocked: "starting".into(),
            })),
            stop: Arc::new(AtomicBool::new(false)),
            out: tx,
            out_rx: Mutex::new(Some(rx)),
            commands_tx: ctx,
            commands_rx: crx,
            found: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn start(&self) {
        let (st, stop, path, found, ctx) =
            (self.st.clone(), self.stop.clone(), self.where_.clone(), self.found.clone(), self.commands_tx.clone());
        std::thread::Builder::new().name("mirror".into()).spawn(move || receive(st, stop, path, found, ctx)).ok();
        if let Some(rx) = self.out_rx.lock().unwrap().take() {
            let (st, path) = (self.st.clone(), self.where_.clone());
            std::thread::Builder::new().name("mirror buttons".into()).spawn(move || send_loop(rx, st, path)).ok();
        }
    }

    pub fn set_blocked(&self, why: &str) {
        self.st.lock().unwrap().blocked = why.to_string();
    }

    pub fn showing(&self) -> bool {
        let s = self.st.lock().unwrap();
        s.showing && s.blocked.is_empty()
    }

    /// The newest picture, as (number, size, RGBA pixels), or None.
    pub fn picture(&self) -> Option<Picture> {
        let s = self.st.lock().unwrap();
        if s.showing && s.blocked.is_empty() {
            s.picture.clone()
        } else {
            None
        }
    }

    fn put(&self, path: &str, body: Json) {
        let _ = self.out.send(Some((path.to_string(), body)));
    }

    pub fn button(&self, key: &str, down: bool) {
        self.put("/api/mfd/button", json!({"button": key, "down": down}));
    }

    pub fn position(&self, n: u8) {
        self.put("/api/mfd/position", json!({"position": n.to_string()}));
    }

    pub fn step(&self, by: i32) {
        self.put("/api/mfd/step", json!({"by": by}));
    }

    pub fn view(&self, glow: f64, brightness: f64) {
        self.put("/api/view", json!({"glow": glow, "brightness": brightness}));
    }

    pub fn connected(&self) -> bool {
        self.st.lock().unwrap().address.is_some()
    }

    pub fn found(&self) -> u64 {
        self.found.load(Ordering::SeqCst)
    }

    /// Settings chosen in the editor since last time, in order.
    pub fn commands(&self) -> Vec<String> {
        self.commands_rx.try_iter().collect()
    }

    /// Tell the editor what the settings are now.
    pub fn settings(&self, state: Json) {
        self.put("/api/mfd/settings", state);
    }

    /// Turned off on the MFD itself.
    pub fn stop_showing(&self) {
        off(&self.st);
        self.put("/api/mfd/show", json!({"on": false}));
    }

    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        off(&self.st);
        let _ = self.out.send(None);
    }
}

fn off(st: &Mutex<State>) {
    let mut s = st.lock().unwrap();
    s.showing = false;
    s.picture = None;
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(timeout)).build()
}

fn receive(
    st: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    path: PathBuf,
    found: Arc<AtomicU64>,
    commands: Sender<String>,
) {
    while !stop.load(Ordering::SeqCst) {
        if let Some(address) = find(&path) {
            if let Err(e) = follow(&st, &stop, &address, &found, &commands) {
                if st.lock().unwrap().address.is_some() {
                    log::info!("the editor stopped answering ({e})");
                }
            }
        }
        st.lock().unwrap().address = None;
        off(&st);
        util::sleep(LOOK_S);
    }
}

/// Stay connected to one editor until it stops answering. Anything unexpected is an error.
fn follow(
    st: &Mutex<State>,
    stop: &AtomicBool,
    address: &(u16, String),
    found: &AtomicU64,
    commands: &Sender<String>,
) -> Result<(), String> {
    let (port, key) = address;
    let agent = agent(ANSWER_S);
    let mut have: i64 = -1;
    while !stop.load(Ordering::SeqCst) {
        let blocked = st.lock().unwrap().blocked.clone();
        let url = format!("http://127.0.0.1:{port}/api/mfd/picture");
        let reply = agent
            .get(&url)
            .query("blocked", &blocked)
            .query("have", &have.to_string())
            .set("X-Editor-Key", key)
            .set("X-From", "mfd")
            .call()
            .map_err(|e| e.to_string())?;
        let show = reply.header("X-Show").unwrap_or("").to_string();
        if reply.status() != 200 || (show != "0" && show != "1") {
            return Err("that isn't the editor".into());
        }
        {
            let mut s = st.lock().unwrap();
            if s.address.is_none() {
                s.address = Some(address.clone());
                found.fetch_add(1, Ordering::SeqCst);
                log::info!("found the editor");
            }
        }
        take(reply.header("X-Commands"), commands);
        if show == "0" {
            let mut sink = Vec::new();
            let _ = reply.into_reader().take(1024).read_to_end(&mut sink);
            have = -1;
            off(st);
            continue;
        }
        let size: usize = reply.header("X-Size").and_then(|v| v.parse().ok()).ok_or("that isn't a picture")?;
        let number: u64 = reply.header("X-Frame").and_then(|v| v.parse().ok()).ok_or("that isn't a picture")?;
        if size == 0 || size > MAX_SIZE {
            return Err("that isn't a picture".into());
        }
        let mut body = Vec::new();
        reply
            .into_reader()
            .take((size * size * 4 + 1024) as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        if body.len() > size * size * 4 + 1024 {
            return Err("that's too big to be a picture".into());
        }
        let current = st.lock().unwrap().picture.as_ref().map(|p| p.0);
        if !body.is_empty() {
            let mut pixels = Vec::new();
            flate2::read::GzDecoder::new(&body[..])
                .take((size * size * 4 + 1) as u64)
                .read_to_end(&mut pixels)
                .map_err(|e| e.to_string())?;
            if pixels.len() != size * size * 4 {
                return Err("that isn't a picture".into());
            }
            let mut s = st.lock().unwrap();
            s.picture = Some((number, size, Arc::new(pixels)));
            s.showing = true;
            have = number as i64;
        } else if current != Some(number) {
            have = -1; // it thinks we have this picture, so ask for it again
        }
    }
    Ok(())
}

fn take(header: Option<&str>, commands: &Sender<String>) {
    let Some(h) = header.filter(|h| !h.is_empty()) else { return };
    let wanted: Option<Vec<String>> = serde_json::from_str::<Json>(h)
        .ok()
        .and_then(|v| v.as_array().map(|a| a.iter().map(|x| x.as_str().map(String::from)).collect::<Option<Vec<_>>>()))
        .flatten();
    match wanted {
        Some(w) if w.len() <= MAX_COMMANDS && w.iter().all(|c| usable(c)) => {
            for c in w {
                let _ = commands.send(c);
            }
        }
        _ => log::warn!("the editor sent settings that can't be used"),
    }
}

/// Pass on buttons, the knob and CONT, in order.
fn send_loop(rx: Receiver<Option<(String, Json)>>, st: Arc<Mutex<State>>, path: PathBuf) {
    let agent = agent(2);
    while let Ok(Some((url, body))) = rx.recv() {
        let address = st.lock().unwrap().address.clone().or_else(|| find(&path));
        let Some((port, key)) = address else { continue };
        let _ = agent
            .post(&format!("http://127.0.0.1:{port}{url}"))
            .set("X-Editor-Key", &key)
            .set("X-From", "mfd")
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
            .map(|r| {
                let mut sink = Vec::new();
                let _ = r.into_reader().take(65536).read_to_end(&mut sink);
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_settings_pass() {
        assert!(usable("ufc:scratchpad=speed"));
        assert!(usable("mcdu:bind=LSK1L=lalt+n"));
        assert!(usable("ecam:lamp_FUEL=quantum_low") && usable("fcu:enabled=on"));
        assert!(usable("wake"));
        assert!(!usable("format-disk:now"), "not a setting the tab has");
        assert!(!usable("ufc:x=\u{7}"), "control characters");
        assert!(!usable(&format!("ufc:scratchpad={}", "x".repeat(MAX_COMMAND))), "too long");
    }
}
