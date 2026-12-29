//! What's known about each ship besides what the game says: its usual name, and how many ejection seats it has.
//! A bundled copy (ships.json), plus a newer one fetched now and then into my-setup/ships_cache.json.
use crate::gamelog::maker;
use crate::util::{self, Json};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, RwLock};

pub const FORMAT: i64 = 1;
pub const BUNDLED: &str = include_str!("../assets/ships.json");
pub const CACHE_NAME: &str = "ships_cache.json";
/// The bundled copy as it is on the main branch now, so updating that file updates everyone's list.
pub const URL: &str = "https://raw.githubusercontent.com/Septimus4/sc-mfd-rs/main/assets/ships.json";
const USER_AGENT: &str = "scmfd-ships/1.0";
const MAX_BYTES: usize = 1024 * 1024;
const MIN_SHIPS: usize = 50;
const MAX_SHIPS: usize = 3000;
const CHECK_EVERY_S: f64 = 24.0 * 3600.0;
const NAME_LETTERS: usize = 40;

fn class_ok(s: &str) -> bool {
    (2..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn words(value: &Json, most: usize) -> Option<String> {
    let t = value.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = t.chars().count();
    if n > 0 && n <= most && !t.chars().any(|c| c.is_control()) {
        Some(t)
    } else {
        None
    }
}

/// A ship list with only what's known and right, or an error.
pub fn clean(data: &Json) -> Result<Json, String> {
    if !(data.get("format").map(|f| f.is_i64() && f.as_i64() == Some(FORMAT)).unwrap_or(false)) {
        return Err("that isn't a ship list this version can read".into());
    }
    let made = data
        .get("made")
        .and_then(|m| m.as_str())
        .filter(|m| {
            let b = m.as_bytes();
            b.len() == 10 && b[4] == b'-' && b[7] == b'-' && m.chars().filter(|c| c.is_ascii_digit()).count() == 8
        })
        .ok_or("the ship list doesn't say when it was made")?;
    let raw = data
        .get("ships")
        .and_then(|s| s.as_array())
        .filter(|s| (MIN_SHIPS..=MAX_SHIPS).contains(&s.len()))
        .ok_or("that isn't the whole ship list")?;
    let mut ships = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in raw {
        let Some(class) = item.get("class").and_then(|c| c.as_str()).filter(|c| class_ok(c)) else { continue };
        let Some(name) = words(item.get("name").unwrap_or(&Value::Null), NAME_LETTERS) else { continue };
        let k = key(class);
        if seen.contains(&k) {
            continue;
        }
        seen.insert(k);
        let mk = item.get("maker").and_then(|m| m.as_str()).filter(|m| class_ok(m)).unwrap_or("");
        let eject = item.get("eject").filter(|e| e.is_i64()).and_then(|e| e.as_i64()).filter(|e| (0..=50).contains(e));
        ships.push(json!({"class": class, "name": name, "maker": mk, "eject": eject}));
    }
    if ships.len() < MIN_SHIPS {
        return Err("too few of the ships in that list can be read".into());
    }
    Ok(
        json!({"format": FORMAT, "made": made, "game": words(data.get("game").unwrap_or(&Value::Null), 60).unwrap_or_default(), "ships": ships}),
    )
}

/// How a ship's class is looked up: the game adds a number to it for each ship that exists.
pub fn key(class_name: &str) -> String {
    let mut s = class_name;
    if let Some(i) = s.rfind('_') {
        let tail = &s[i + 1..];
        if tail.len() >= 5 && tail.chars().all(|c| c.is_ascii_digit()) {
            s = &s[..i];
        }
    }
    s.to_lowercase()
}

/// A ship's name as the MFD shows it: its maker, then its name.
pub fn title(ship: &Json) -> String {
    let mk = maker(ship["maker"].as_str().unwrap_or(""))
        .or_else(|| maker(ship["class"].as_str().unwrap_or("").split('_').next().unwrap_or("")))
        .unwrap_or("");
    let name = ship["name"].as_str().unwrap_or("").to_uppercase();
    if mk.is_empty() || name.starts_with(mk) {
        name
    } else {
        format!("{mk} {name}")
    }
}

#[derive(Default, Clone)]
pub struct Ships {
    pub made: String,
    pub game: String,
    by_class: HashMap<String, Json>,
}

impl Ships {
    pub fn from(data: &Json) -> Self {
        let mut by_class = HashMap::new();
        for s in data["ships"].as_array().cloned().unwrap_or_default() {
            by_class.insert(key(s["class"].as_str().unwrap_or("")), s);
        }
        Ships {
            made: data["made"].as_str().unwrap_or("").into(),
            game: data["game"].as_str().unwrap_or("").into(),
            by_class,
        }
    }

    pub fn len(&self) -> usize {
        self.by_class.len()
    }

    pub fn find(&self, names: &[Option<&str>]) -> Option<Json> {
        names.iter().flatten().filter(|n| !n.is_empty()).find_map(|n| self.by_class.get(&key(n)).cloned())
    }

    pub fn titles(&self) -> Vec<String> {
        let mut t: Vec<String> = self.by_class.values().map(title).collect();
        t.sort();
        t.dedup();
        t
    }
}

fn read_text(text: &str, what: &str) -> Option<Json> {
    if text.len() > MAX_BYTES {
        log::warn!("{what} can't be used: it's too big to be the ship list");
        return None;
    }
    match serde_json::from_str::<Json>(text).map_err(|e| e.to_string()).and_then(|v| clean(&v)) {
        Ok(d) => Some(d),
        Err(e) => {
            log::warn!("{what} can't be used: {e}");
            None
        }
    }
}

/// The newest ship list on this PC.
pub fn load(folder: Option<&Path>) -> Ships {
    let mut found: Vec<Json> = Vec::new();
    if let Some(d) = read_text(BUNDLED, "ships.json") {
        found.push(d);
    }
    if let Some(f) = folder {
        if let Ok(t) = std::fs::read_to_string(f.join(CACHE_NAME)) {
            if let Some(d) = read_text(&t, CACHE_NAME) {
                found.push(d);
            }
        }
    }
    found
        .into_iter()
        .max_by(|a, b| a["made"].as_str().cmp(&b["made"].as_str()))
        .map(|d| Ships::from(&d))
        .unwrap_or_default()
}

pub fn fetch() -> Result<Json, String> {
    let body = crate::net::get(URL, USER_AGENT, MAX_BYTES, 20)?;
    let text = String::from_utf8(body).map_err(|e| e.to_string())?;
    let v: Json = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    clean(&v)
}

/// The ship list for the MFD app: the newest one on this PC, kept up to date in the background.
pub struct ShipList {
    folder: PathBuf,
    network: bool,
    pub ships: RwLock<Ships>,
    pub use_: Mutex<bool>,
    pub update: Mutex<bool>,
    pub error: Mutex<Option<String>>,
    wake: (Mutex<bool>, Condvar),
    started: Mutex<bool>,
}

impl ShipList {
    pub fn new(folder: &Path, network: bool, use_: bool, update: bool) -> Arc<Self> {
        Arc::new(ShipList {
            folder: folder.to_path_buf(),
            network,
            ships: RwLock::new(load(Some(folder))),
            use_: Mutex::new(use_),
            update: Mutex::new(update),
            error: Mutex::new(None),
            wake: (Mutex::new(false), Condvar::new()),
            started: Mutex::new(false),
        })
    }

    pub fn find(&self, names: &[Option<&str>]) -> Option<Json> {
        if *self.use_.lock().unwrap() {
            self.ships.read().unwrap().find(names)
        } else {
            None
        }
    }

    pub fn choose(&self, use_: Option<bool>, update: Option<bool>) {
        if let Some(u) = use_ {
            *self.use_.lock().unwrap() = u;
        }
        if let Some(u) = update {
            *self.update.lock().unwrap() = u;
        }
        *self.wake.0.lock().unwrap() = true;
        self.wake.1.notify_all();
    }

    pub fn start(self: &Arc<Self>) {
        let mut st = self.started.lock().unwrap();
        if !self.network || *st {
            return;
        }
        *st = true;
        let me = self.clone();
        std::thread::Builder::new().name("ships".into()).spawn(move || me.run()).ok();
    }

    fn run(&self) {
        let mut checked: Option<f64> = None;
        loop {
            let (u, up) = (*self.use_.lock().unwrap(), *self.update.lock().unwrap());
            if u && up && checked.map(|c| util::mono() - c >= CHECK_EVERY_S).unwrap_or(true) {
                checked = Some(util::mono());
                self.refresh();
            }
            let g = self.wake.0.lock().unwrap();
            let (mut g, _) = self.wake.1.wait_timeout_while(g, std::time::Duration::from_secs(600), |w| !*w).unwrap();
            if *g {
                *g = false;
                if *self.update.lock().unwrap() && self.error.lock().unwrap().is_some() {
                    checked = None;
                }
            }
        }
    }

    pub fn refresh(&self) {
        match fetch() {
            Ok(data) => {
                let newer = data["made"].as_str().unwrap_or("") > self.ships.read().unwrap().made.as_str();
                if newer {
                    let cache = self.folder.join(CACHE_NAME);
                    let _ = util::write_bytes_atomic(&cache, data.to_string().as_bytes(), &util::RETRY_S);
                    let s = Ships::from(&data);
                    log::info!(
                        "ship list updated: {} ships, made {} for {}",
                        s.len(),
                        s.made,
                        if s.game.is_empty() { "?" } else { &s.game }
                    );
                    *self.ships.write().unwrap() = s;
                }
                *self.error.lock().unwrap() = None;
            }
            Err(e) => {
                let made = self.ships.read().unwrap().made.clone();
                log::info!(
                    "no newer ship list this time ({e}): using the one from {}",
                    if made.is_empty() { "nowhere" } else { &made }
                );
                *self.error.lock().unwrap() = Some(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_loads() {
        let s = load(None);
        assert!(s.len() > 50);
        let z = s.find(&[Some("RSI_Zeus_CL_123456")]);
        assert!(z.is_some());
    }
}
