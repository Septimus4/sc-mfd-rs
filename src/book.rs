//! Your panels on the MFD: which ones each switch position has, and which one is showing.
//!
//! Your library can have more panels than the switch. Each position has one or more of them, and SYM moves between
//! them. You can change what's on each position at any time: in the editor, or in the MFD's MENU. Both save it in
//! switch.json, and both notice when the other one changes it, or when a panel is saved, added or deleted.
use crate::panel::{Store, FIRST, POSITIONS};
use crate::situation::{self, Now};
use crate::util::{self, Json};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;

/// What to say when a panel appears. place: which one it is on this position, or None if it was just opened.
pub fn panel_popup(position: &str, name: &str, place: Option<(usize, usize)>) -> String {
    match place {
        None => name.to_string(),
        Some((at, of)) => {
            format!("{position} · {name}") + &if of > 1 { format!("\n{at} OF {of}") } else { String::new() }
        }
    }
}

type Stamp = (u64, u64, u64);

pub struct Book {
    pub store: Store,
    /// id -> panel, in order
    pub panels: Vec<(String, Json)>,
    /// position -> its panels
    pub switch: BTreeMap<String, Vec<String>>,
    /// position -> {situation key: panel}
    pub auto: BTreeMap<String, Vec<(String, String)>>,
    /// control -> what it does instead of its usual job
    pub controls: Json,
    /// a panel you opened that isn't on this position, until you move the switch or use SYM
    pub visiting: Option<String>,
    pub current: BTreeMap<String, String>,
    seen: BTreeMap<String, Option<Stamp>>,
    next: f64,
}

const EVERY_S: f64 = 0.5;

fn stamp(path: &std::path::Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m.last_write_time();
    // a save replaces the file with a new one, so its creation time changes too
    Some((mtime, m.len(), m.creation_time()))
}

impl Book {
    pub fn new(store: Store, current: Option<&Json>) -> Book {
        let mut b = Book {
            store,
            panels: Vec::new(),
            switch: BTreeMap::new(),
            auto: BTreeMap::new(),
            controls: json!({}),
            visiting: None,
            current: BTreeMap::new(),
            seen: BTreeMap::new(),
            next: 0.0,
        };
        b.refresh();
        if let Some(cur) = current.and_then(|c| c.as_object()) {
            for pos in POSITIONS {
                if let Some(id) = cur.get(pos).and_then(|v| v.as_str()) {
                    if b.switch[pos].iter().any(|x| x == id) {
                        b.current.insert(pos.into(), id.into());
                    }
                }
            }
        }
        b
    }

    pub fn panel(&self, id: &str) -> Option<&Json> {
        self.panels.iter().find(|(k, _)| k == id).map(|(_, p)| p)
    }

    pub fn has(&self, id: &str) -> bool {
        self.panel(id).is_some()
    }

    pub fn ids(&self) -> Vec<String> {
        self.panels.iter().map(|(k, _)| k.clone()).collect()
    }

    pub fn name(&self, id: &str) -> String {
        self.panel(id).and_then(|p| p["name"].as_str()).unwrap_or("PANEL").to_string()
    }

    fn stamps(&self) -> BTreeMap<String, Option<Stamp>> {
        let mut out = BTreeMap::new();
        for pid in self.store.ids() {
            if let Ok(f) = self.store.file(&pid) {
                if let Some(s) = stamp(&f) {
                    out.insert(format!("p:{pid}"), Some(s));
                }
            }
        }
        for (k, p) in [
            ("switch", &self.store.switch_path),
            ("auto", &self.store.auto_path),
            ("controls", &self.store.controls_path),
        ] {
            if let Some(s) = stamp(p) {
                out.insert(k.to_string(), Some(s));
            }
        }
        out
    }

    /// Look for changes now and then. True if anything changed.
    pub fn poll(&mut self) -> bool {
        let now = util::mono();
        if now < self.next {
            return false;
        }
        self.next = now + EVERY_S;
        self.stamps() != self.seen && self.refresh()
    }

    /// Read whatever has changed. True if anything's different. A panel that can't be read keeps the version that's
    /// already here.
    pub fn refresh(&mut self) -> bool {
        let before = (self.panels.clone(), self.switch.clone(), self.auto.clone(), self.controls.clone());
        let mut stamps = self.stamps();
        let mut found = Vec::new();
        for key in stamps.keys().cloned().collect::<Vec<_>>() {
            let Some(pid) = key.strip_prefix("p:") else { continue };
            let mut panel = self.panel(pid).cloned();
            if panel.is_none() || stamps.get(&key) != self.seen.get(&key) {
                match self.store.file(pid).map_err(|e| e.message).and_then(|f| Store::read(&f).map_err(|e| e.message)) {
                    Ok(p) => panel = Some(p),
                    Err(e) => {
                        if panel.is_none() {
                            let (p, message) = self.store.load(pid);
                            if !message.is_empty() {
                                log::warn!("{message}");
                            }
                            panel = p;
                        } else {
                            log::warn!("panel {pid} can't be read, so the MFD keeps the one it has: {e}");
                        }
                        stamps.insert(key.clone(), None); // read it again next time
                    }
                }
            }
            if let Some(p) = panel {
                found.push((pid.to_string(), p));
            }
        }
        self.panels = if !found.is_empty() {
            found
        } else if !before.0.is_empty() {
            before.0.clone()
        } else {
            vec![(FIRST.to_string(), self.store.original())]
        };
        let ids = self.ids();
        let sw = self.store.switch(&ids);
        self.use_switch(&sw);
        let auto = self.store.auto(&ids);
        self.auto = POSITIONS
            .iter()
            .map(|p| {
                let rules = auto[*p]
                    .as_object()
                    .map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect())
                    .unwrap_or_default();
                (p.to_string(), rules)
            })
            .collect();
        self.controls = self.store.controls();
        self.seen = stamps;
        (self.panels.clone(), self.switch.clone(), self.auto.clone(), self.controls.clone()) != before
    }

    fn use_switch(&mut self, sw: &Json) {
        let mut new_switch = BTreeMap::new();
        for pos in POSITIONS {
            let new: Vec<String> = sw[pos]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let new = if new.is_empty() { vec![self.ids()[0].clone()] } else { new };
            let old = self.switch.get(pos).cloned().unwrap_or_default();
            let current = self.current.get(pos).cloned();
            if current.as_ref().map(|c| !new.contains(c)).unwrap_or(true) {
                // if it was swapped for another panel, show the one that took its place
                let at = current.and_then(|c| old.iter().position(|x| *x == c)).unwrap_or(0);
                self.current.insert(pos.into(), new[at.min(new.len() - 1)].clone());
            }
            new_switch.insert(pos.to_string(), new);
        }
        self.switch = new_switch;
        if let Some(v) = &self.visiting {
            if !self.has(v) {
                self.visiting = None;
            }
        }
    }

    pub fn switch_json(&self) -> Json {
        Value::Object(self.switch.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
    }

    /// The panel to show.
    pub fn at(&self, position: &str) -> String {
        self.visiting.clone().unwrap_or_else(|| self.current[position].clone())
    }

    /// The switch moved here.
    pub fn go(&mut self, position: &str) -> String {
        self.visiting = None;
        self.current[position].clone()
    }

    /// Is the panel on this position the only one there?
    pub fn alone(&self, position: &str) -> bool {
        self.visiting.is_none() && self.switch[position].len() <= 1
    }

    /// SYM: the next or previous panel on this position. After opening one from elsewhere, it goes back first.
    pub fn step(&mut self, position: &str, by: i32) -> String {
        if self.visiting.is_none() {
            let ids = &self.switch[position];
            let at = ids.iter().position(|x| *x == self.current[position]).unwrap_or(0) as i32;
            let n = ids.len() as i32;
            let next = ids[((at + by) % n + n) as usize % n as usize].clone();
            self.current.insert(position.into(), next);
        }
        self.visiting = None;
        self.current[position].clone()
    }

    /// A button or MENU opened this panel.
    pub fn open(&mut self, position: &str, pid: &str) {
        if self.switch[position].iter().any(|x| x == pid) {
            self.current.insert(position.into(), pid.into());
            self.visiting = None;
        } else {
            self.visiting = Some(pid.into());
        }
    }

    /// Put a panel on this position, in place of the one it's showing now. Saved straight away.
    pub fn put_here(&mut self, position: &str, pid: &str) -> Result<(), String> {
        self.refresh(); // start from the newest version, in case the editor just changed it
        let mut sw = self.switch.clone();
        let ids = sw.get_mut(position).ok_or("no such position")?;
        if !ids.iter().any(|x| x == pid) {
            let at = ids.iter().position(|x| *x == self.current[position]).unwrap_or(0);
            ids[at] = pid.to_string();
            let j = Value::Object(sw.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
            self.store.save_switch(&j, &self.ids()).map_err(|e| e.message)?;
        }
        self.switch = sw;
        self.current.insert(position.into(), pid.into());
        self.visiting = None;
        Ok(())
    }

    /// The panel this position shows by itself for what you're doing, or None. The most particular situation that
    /// fits wins. Only panels that are on the position count.
    pub fn best(&self, position: &str, now: &Now) -> Option<String> {
        let mut best: Option<(u8, String)> = None;
        for (key, pid) in self.auto.get(position).map(|v| v.as_slice()).unwrap_or(&[]) {
            if let Some(score) = situation::fits(key, now) {
                if self.switch[position].contains(pid) && best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                    best = Some((score, pid.clone()));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Show this panel on this position: it changed by itself.
    pub fn choose(&mut self, position: &str, pid: &str) {
        self.current.insert(position.into(), pid.into());
        self.visiting = None;
    }

    /// (which one this is, how many there are) on this position, or None for one you opened from elsewhere.
    pub fn place(&self, position: &str) -> Option<(usize, usize)> {
        if self.visiting.is_some() {
            return None;
        }
        let ids = &self.switch[position];
        Some((ids.iter().position(|x| *x == self.current[position]).unwrap_or(0) + 1, ids.len()))
    }

    pub fn control(&self, act: &str) -> Option<Json> {
        self.controls.get(act).filter(|v| v.is_object()).cloned()
    }
}
