//! The panel editor: a page in your browser that shows every change on a live preview.
//!
//!   SC-MFD.exe --editor                        open the editor
//!   SC-MFD.exe --editor --start-from FOLDER    start with the panel in older settings (FOLDER\config.json)
//!
//! The page is only available on this PC. Its address has a new random key each time, and every request needs that
//! key, so other websites can't change your panel. Nothing here sends keys or controls the MFD (see preview.rs). With
//! Show on MFD, the MFD app asks for pictures of the preview and decides whether to show them (see mirror.rs).
use crate::book::{panel_popup, Book};
use crate::config;
use crate::core::Args;
use crate::keys;
use crate::layout;
use crate::logger;
use crate::mirror;
use crate::panel::{self, PanelError, Store, POSITIONS};
use crate::preview::{Preview, SITUATIONS};
use crate::ships;
use crate::situation;
use crate::styles;
use crate::util::{self, Json};
use base64::Engine;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const FILES: [(&str, &str, &str); 4] = [
    ("/", "index.html", "text/html; charset=utf-8"),
    ("/editor.css", "editor.css", "text/css; charset=utf-8"),
    ("/editor.js", "editor.js", "text/javascript; charset=utf-8"),
    ("/icon.svg", "icon.svg", "image/svg+xml"),
];
const WEB: [(&str, &[u8]); 4] = [
    ("index.html", include_bytes!("../assets/web/index.html")),
    ("editor.css", include_bytes!("../assets/web/editor.css")),
    ("editor.js", include_bytes!("../assets/web/editor.js")),
    ("icon.svg", include_bytes!("../assets/web/icon.svg")),
];
const FPS: f64 = 30.0;
/// draw while the page has asked for a picture this recently
const WATCHED_S: f64 = 3.0;
/// how long the page waits for a new picture before asking again
const WAIT_S: f64 = 10.0;
/// close once the page has been gone for this long
const IDLE_STOP_S: f64 = 600.0;
const MAX_BODY: usize = 256 * 1024;
/// Requests answered at once (the page's long polls hold a few open).
const MAX_REQUESTS: usize = 32;
/// a backup is the one thing the page sends that can be bigger
const MAX_RESTORE: usize = 2 * 1024 * 1024;
const MAX_UNDO: usize = 200;
/// typing in the same box counts as one change, unless you pause for this long
const MERGE_S: f64 = 1.5;
const DRAFT_SAVE_S: f64 = 1.0;
/// how long the MFD app waits for a new picture before asking again
const MFD_WAIT_S: f64 = 1.0;
/// the MFD app has closed if it hasn't asked for this long
const MFD_GONE_S: f64 = 4.0;
/// the page has closed if it's been quiet for this long (hidden pages check in once a minute)
const PAGE_GONE_S: f64 = 75.0;
/// why the MFD app can't show the preview
const MFD_BLOCKED: [&str; 4] = ["game", "screen", "setup", "starting"];
const MODIFIERS: [&str; 6] = ["lctrl", "lshift", "lalt", "rctrl", "rshift", "ralt"];
const MAX_COMMANDS: usize = 40;
/// how long a request waits for the main thread
const CALL_TIMEOUT_S: f64 = 15.0;

/// Changes whenever the program does.
fn build() -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    eat(env!("CARGO_PKG_VERSION").as_bytes());
    if let Some(m) = std::env::current_exe().ok().and_then(|e| std::fs::metadata(e).ok()) {
        eat(&m.len().to_le_bytes());
        let t = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        eat(&t.to_le_bytes());
    }
    format!("{h:016x}")
}

/// Why a request didn't work.
#[derive(Debug)]
pub enum Fail {
    /// something about the panel isn't right (422)
    Panel(PanelError),
    /// something was changed somewhere else, such as in another tab or on the MFD (409)
    Conflict(String),
    /// the main thread didn't answer in time (503)
    Busy,
    /// Windows couldn't save it (500)
    Save(String),
}

impl From<PanelError> for Fail {
    fn from(e: PanelError) -> Self {
        Fail::Panel(e)
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::Save(e.to_string())
    }
}

fn conflict<T>(text: &str) -> Result<T, Fail> {
    Err(Fail::Conflict(text.to_string()))
}

fn panel_err<T>(text: impl Into<String>, where_: &str) -> Result<T, Fail> {
    Err(Fail::Panel(PanelError::new(text, where_)))
}

const OTHER_TAB: &str = "This panel was also changed in another tab, so here's that version.";
const SWITCH_CHANGED: &str = "The switch was just changed somewhere else, so here's the newest version.";
const CHANGED: &str = "That was just changed somewhere else, so here's the newest version.";

type Reply = Result<Json, Fail>;

/// One of your panels while you edit it.
struct Doc {
    saved: Json,
    draft: Json,
    undo_list: Vec<Json>,
    redo_list: Vec<Json>,
    merge: Option<(String, f64)>,
    /// changes whenever the draft does, and is never used again
    rev: u64,
    /// when to keep its unsaved changes in a file
    keep_at: Option<f64>,
}

impl Doc {
    fn new(saved: Json, rev: u64) -> Doc {
        Doc {
            draft: saved.clone(),
            saved,
            undo_list: Vec::new(),
            redo_list: Vec::new(),
            merge: None,
            rev,
            keep_at: None,
        }
    }
}

fn push_undo(list: &mut Vec<Json>, v: Json) {
    list.push(v);
    if list.len() > MAX_UNDO {
        let extra = list.len() - MAX_UNDO;
        list.drain(..extra);
    }
}

/// Your panels while you edit them, the switch, and the preview. Only used from the main thread.
///
/// Changes to a panel are drafts until you save them, and each panel has its own undo. Your library and the switch
/// are different: adding, deleting or swapping panels happens straight away.
pub struct Session {
    book: Book,
    ships_seen: (Option<std::time::SystemTime>, Vec<String>),
    /// the switch position you're working on
    position: String,
    /// goes up with every change, so pages know when to ask for the newest version
    pub stamp: u64,
    rev: u64,
    sets: Json,
    first: Json,
    docs: HashMap<String, Doc>,
    message: String,
    deleted: Vec<Json>,
    /// deleted panel's file -> where it was on the switch: {position: index}
    removed: HashMap<String, Vec<(String, usize)>>,
    /// what "use on every panel" changed, to undo it: [(panel, its rev), ...]
    spread: Vec<(String, u64)>,
    settings_path: PathBuf,
    settings: Json,
    all_ships: Vec<String>,
    usual: Json,
    /// or "try": what the MFD's buttons do while the preview is on the MFD
    mode: String,
    /// how many buttons have been chosen on the MFD, and the last one
    pub picked: (u64, String),
    shown: Option<String>,
    pub preview: Preview,
}

impl Session {
    pub fn new(store: Store, cfg: &Json, state: &Json) -> Session {
        let mut problems: Vec<String> = Vec::new();
        if let Err(e) = store.set_up() {
            problems.push(format!("Your panels couldn't be set up ({e})."));
        }
        problems.extend(store.library().1);
        let (sets, problem) = store.load_sets();
        problems.push(problem);
        let first = store.original();
        let old_draft = store.folder.join("draft.json"); // from before there were several panels
        if let Ok(f) = store.draft_file(panel::FIRST) {
            if old_draft.exists() && !f.exists() {
                let _ = std::fs::create_dir_all(&store.drafts);
                if let Err(e) = std::fs::rename(&old_draft, &f) {
                    log::warn!("couldn't move the unsaved changes: {e}");
                }
            }
        }
        let book = Book::new(store, None);
        let settings_path = book.store.folder.join("editor-settings.json");
        let known = if cfg["ships"]["enabled"] != json!(false) {
            ships::load(Some(&book.store.folder)).titles()
        } else {
            vec![]
        };
        let all_ships: Vec<String> = known.into_iter().filter(|n| situation::ship_name(n).is_some()).collect();
        let usual = json!({"minutes": cfg["hangar"].get("closing_soon_min").cloned().unwrap_or(json!(30)),
                           "assists": cfg["ship_page"].get("assist_defaults").cloned().unwrap_or(json!({}))});
        let pos = "1".to_string();
        let shown = book.at(&pos);
        let draft0 = book.panel(&shown).cloned().unwrap_or_else(panel::starter);
        let preview = Preview::new(&draft0, Some(cfg), state, Some(shown.clone()));
        let mut s = Session {
            book,
            ships_seen: (None, Vec::new()),
            position: pos,
            stamp: 1,
            rev: 0,
            sets,
            first,
            docs: HashMap::new(),
            message: String::new(),
            deleted: Vec::new(),
            removed: HashMap::new(),
            spread: Vec::new(),
            settings_path,
            settings: json!({"joystick": null, "keys_checked": false}),
            all_ships,
            usual,
            mode: "edit".into(),
            picked: (0, String::new()),
            shown: Some(shown),
            preview,
        };
        let panels = s.book.panels.clone();
        for (pid, p) in panels {
            let d = s.open_doc(&pid, &p);
            s.docs.insert(pid, d);
        }
        let unsaved: Vec<String> =
            s.ordered().iter().filter(|(_, d)| d.draft != d.saved).map(|(_, d)| name_of(&d.draft)).collect();
        if !unsaved.is_empty() {
            let which = if s.docs.len() > 1 { format!(" ({})", unsaved.join(", ")) } else { String::new() };
            problems.push(format!(
                "Your unsaved changes from last time are back{which}. Press Discard if you don't want them."
            ));
        }
        s.message = problems.into_iter().filter(|m| !m.is_empty()).collect::<Vec<_>>().join(" ");
        s.deleted = s.book.store.deleted(10);
        if let Some(data) = util::read_json(&s.settings_path) {
            s.use_settings(&data);
        }
        s.update_names();
        // the preview shows the draft, which may have unsaved changes from last time
        let cur = s.current();
        let draft = s.docs[&cur].draft.clone();
        s.preview.set_panel(&draft);
        s
    }

    // ---- the panel you're editing ----

    /// The id of the panel you're editing, which is also the one in the preview.
    fn current(&self) -> String {
        self.book.at(&self.position)
    }

    fn doc(&self) -> &Doc {
        &self.docs[&self.current()]
    }

    fn draft(&self) -> &Json {
        &self.doc().draft
    }

    /// The docs, in your library's order.
    fn ordered(&self) -> Vec<(&String, &Doc)> {
        self.book.panels.iter().filter_map(|(pid, _)| self.docs.get_key_value(pid)).collect()
    }

    fn next_rev(&mut self) -> u64 {
        self.rev += 1;
        self.rev
    }

    fn update_names(&mut self) {
        self.preview.names = self.docs.iter().map(|(k, d)| (k.clone(), name_of(&d.draft))).collect();
    }

    /// Get a panel ready to edit, with any unsaved changes from before.
    fn open_doc(&mut self, pid: &str, panel: &Json) -> Doc {
        let rev = self.next_rev();
        let mut doc = Doc::new(panel.clone(), rev);
        if let Ok(f) = self.book.store.draft_file(pid) {
            if f.exists() {
                match Store::read(&f) {
                    Ok(d) => doc.draft = d,
                    Err(e) => log::warn!("couldn't read the unsaved changes for {pid}: {e}"),
                }
            }
        }
        doc
    }

    /// The panel a request means, which the page says, because the MFD's switch can change which one you're editing
    /// at any time.
    fn doc_for(&self, data: Option<&Json>, check_rev: bool) -> Result<String, Fail> {
        let pid = match data.and_then(|d| d.get("id")) {
            None => self.current(),
            Some(v) => match v.as_str() {
                Some(s) => s.to_string(),
                None => return conflict("That panel isn't in your library any more."),
            },
        };
        let Some(doc) = self.docs.get(&pid) else { return conflict("That panel isn't in your library any more.") };
        if check_rev {
            if let Some(d) = data {
                if d.get("rev").and_then(|r| r.as_u64()) != Some(doc.rev) {
                    return conflict(OTHER_TAB);
                }
            }
        }
        Ok(pid)
    }

    /// Show the panel you're editing, if it isn't already.
    fn show_current(&mut self, popup: bool) {
        self.stamp += 1;
        let pid = self.current();
        if Some(&pid) != self.shown.as_ref() {
            self.shown = Some(pid.clone());
            let draft = self.docs[&pid].draft.clone();
            let text = if popup { self.popup() } else { String::new() };
            self.preview.switch_panel(&pid, &draft, &text);
        } else if popup {
            let text = self.popup();
            self.preview.app.c.popup_text(&text, 1.5);
        }
    }

    fn popup(&self) -> String {
        panel_popup(&self.position, &name_of(self.draft()), self.book.place(&self.position))
    }

    pub fn select(&mut self, data: &Json) -> Reply {
        let pid = data["open"].as_str().unwrap_or("").to_string();
        self.doc_for(Some(&json!({"id": pid})), false)?;
        let position = data["position"].as_str().filter(|p| POSITIONS.contains(p)).map(String::from);
        self.select_panel(&pid, position);
        Ok(self.changes())
    }

    fn select_panel(&mut self, pid: &str, position: Option<String>) {
        let mut position = position;
        if position.is_none() && !self.book.switch[&self.position].iter().any(|x| x == pid) {
            position = self.book.switch.iter().find(|(_, ids)| ids.iter().any(|x| x == pid)).map(|(p, _)| p.clone());
        }
        if let Some(p) = position {
            self.position = p;
        }
        let pos = self.position.clone();
        self.book.open(&pos, pid);
        self.show_current(false);
    }

    /// You opened a panel with one of the buttons you're trying.
    fn opened(&mut self, pid: &str) {
        let pos = self.position.clone();
        self.book.open(&pos, pid);
        self.show_current(true);
    }

    // ---- changes ----

    fn use_panel(&mut self, pid: &str, panel: Json) {
        if Some(pid) == self.shown.as_deref() {
            self.preview.set_panel(&panel);
        }
        let rev = self.next_rev();
        let doc = self.docs.get_mut(pid).unwrap();
        doc.draft = panel;
        doc.rev = rev;
        if doc.keep_at.is_none() {
            doc.keep_at = Some(util::mono() + DRAFT_SAVE_S);
        }
        self.stamp += 1;
        self.update_names();
    }

    pub fn change(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), true)?;
        let new = panel::clean(&data["panel"])?;
        if new != self.docs[&pid].draft {
            let merge = data["merge"].as_str().map(String::from);
            let now = util::mono();
            let doc = self.docs.get_mut(&pid).unwrap();
            let same = match (&merge, &doc.merge) {
                (Some(m), Some((was, at))) => m == was && now - at < MERGE_S && !doc.undo_list.is_empty(),
                _ => false,
            };
            if !same {
                let d = doc.draft.clone();
                push_undo(&mut doc.undo_list, d);
            }
            doc.merge = merge.map(|m| (m, now));
            doc.redo_list.clear();
            self.use_panel(&pid, new);
        }
        let mut out = self.changes();
        out["sent_rev"] = json!(self.docs[&pid].rev);
        Ok(out)
    }

    /// Change everything at once. It can be undone.
    fn replace(&mut self, pid: &str, panel: Json) {
        let doc = self.docs.get_mut(pid).unwrap();
        if panel != doc.draft {
            let d = doc.draft.clone();
            push_undo(&mut doc.undo_list, d);
            doc.redo_list.clear();
            doc.merge = None;
            self.use_panel(pid, panel);
        }
    }

    fn step_back(&mut self, pid: &str) {
        let doc = self.docs.get_mut(pid).unwrap();
        if let Some(prev) = doc.undo_list.pop() {
            let d = doc.draft.clone();
            doc.redo_list.push(d);
            doc.merge = None;
            self.use_panel(pid, prev);
        }
    }

    pub fn undo(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), false)?;
        self.step_back(&pid);
        Ok(self.changes())
    }

    pub fn redo(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), false)?;
        let doc = self.docs.get_mut(&pid).unwrap();
        if let Some(next) = doc.redo_list.pop() {
            let d = doc.draft.clone();
            doc.undo_list.push(d);
            doc.merge = None;
            self.use_panel(&pid, next);
        }
        Ok(self.changes())
    }

    pub fn discard(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), false)?;
        let saved = self.docs[&pid].saved.clone();
        self.replace(&pid, saved);
        Ok(self.changes())
    }

    pub fn save(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), true)?;
        self.save_doc(&pid)?;
        Ok(self.changes())
    }

    /// Save every panel with unsaved changes. If one can't be saved, the others still are.
    pub fn save_all(&mut self, data: &Json) -> Reply {
        self.doc_for(Some(data), true)?;
        let mut problem = None;
        let ids: Vec<String> =
            self.ordered().iter().filter(|(_, d)| d.draft != d.saved).map(|(k, _)| (*k).clone()).collect();
        for pid in ids {
            if let Err(e) = self.save_doc(&pid) {
                problem.get_or_insert(e);
            }
        }
        if let Some(p) = problem {
            return Err(p);
        }
        Ok(self.changes())
    }

    fn save_doc(&mut self, pid: &str) -> Result<(), Fail> {
        let draft = self.docs[pid].draft.clone();
        let saved = self.book.store.save(&draft, pid)?;
        let doc = self.docs.get_mut(pid).unwrap();
        doc.saved = saved;
        doc.merge = None;
        self.stamp += 1;
        self.save_draft(pid);
        self.refresh();
        Ok(())
    }

    /// Keep a panel's unsaved changes in a file, in case the editor or PC stops.
    fn save_draft(&mut self, pid: &str) {
        let Ok(path) = self.book.store.draft_file(pid) else { return };
        let Some(doc) = self.docs.get_mut(pid) else { return };
        doc.keep_at = None;
        let r = if doc.draft == doc.saved {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let _ = std::fs::create_dir_all(&self.book.store.drafts);
            panel::write(&path, &doc.draft)
        };
        if let Err(e) = r {
            log::warn!("couldn't keep the unsaved changes for {pid}: {e}");
        }
    }

    /// Keep every panel's unsaved changes, before closing.
    pub fn save_drafts(&mut self) {
        let ids: Vec<String> = self
            .docs
            .iter()
            .filter(|(_, d)| d.keep_at.is_some() || d.draft != d.saved)
            .map(|(k, _)| k.clone())
            .collect();
        for pid in ids {
            self.save_draft(&pid);
        }
    }

    pub fn tick(&mut self) {
        let now = util::mono();
        let due: Vec<String> = self
            .docs
            .iter()
            .filter(|(_, d)| d.keep_at.map(|t| now >= t).unwrap_or(false))
            .map(|(k, _)| k.clone())
            .collect();
        for pid in due {
            self.save_draft(&pid);
        }
        let before = self.book.panels.clone();
        if self.book.poll() {
            self.follow(&before);
        }
        for pid in std::mem::take(&mut self.preview.opened) {
            if self.docs.contains_key(&pid) {
                self.opened(&pid);
            }
        }
    }

    /// Something changed outside the editor, such as a panel put on the switch in the MFD's MENU. Your unsaved changes
    /// are always kept.
    fn follow(&mut self, before: &[(String, Json)]) {
        for (pid, panel) in self.book.panels.clone() {
            if !self.docs.contains_key(&pid) {
                let d = self.open_doc(&pid, &panel);
                self.docs.insert(pid, d);
                continue;
            }
            let was = before.iter().find(|(k, _)| *k == pid).map(|(_, p)| p);
            if was != Some(&panel) && panel != self.docs[&pid].saved {
                let doc = self.docs.get_mut(&pid).unwrap();
                let unchanged = doc.draft == doc.saved;
                doc.saved = panel.clone();
                if unchanged {
                    self.replace(&pid, panel);
                }
            }
        }
        self.tidy_docs();
        self.update_names();
        self.show_current(false);
    }

    fn tidy_docs(&mut self) {
        let gone: Vec<String> = self.docs.keys().filter(|k| !self.book.has(k)).cloned().collect();
        for pid in gone {
            self.save_draft(&pid); // in case it's put back
            self.docs.remove(&pid);
        }
    }

    fn ids(&self) -> Vec<String> {
        self.book.ids()
    }

    // ---- your library and the switch: saved straight away ----

    /// Put these panels on one switch position. was: the ones the page thought were there, so a change that was just
    /// made on the MFD is never lost. open: a panel to show next.
    pub fn set_switch(&mut self, data: &Json) -> Reply {
        let Some(position) = data["position"].as_str().filter(|p| POSITIONS.contains(p)).map(String::from) else {
            return panel_err("The switch has positions 1, 2 and 3", "switch");
        };
        self.refresh();
        if data["was"] != json!(self.book.switch[&position]) {
            return conflict(SWITCH_CHANGED);
        }
        let mut positions = self.book.switch_json();
        positions[&position] = data["ids"].clone();
        self.save_switch(&positions)?;
        if let Some(opened) = data["open"].as_str().filter(|o| self.docs.contains_key(*o)).map(String::from) {
            let on = self.book.switch[&position].contains(&opened);
            self.select_panel(&opened, if on { Some(position) } else { None });
        }
        self.show_current(false);
        Ok(self.changes())
    }

    fn auto_json(&self) -> Json {
        Json::Object(
            self.book
                .auto
                .iter()
                .map(|(p, rules)| (p.clone(), Json::Object(rules.iter().map(|(k, v)| (k.clone(), json!(v))).collect())))
                .collect(),
        )
    }

    /// Choose the panel one switch position shows by itself in one situation, or none. Saved straight away. A panel
    /// that isn't on that position yet is put on it too. was: the panel the page thought it had.
    pub fn set_auto(&mut self, data: &Json) -> Reply {
        let Some(position) = data["position"].as_str().filter(|p| POSITIONS.contains(p)).map(String::from) else {
            return panel_err("The switch has positions 1, 2 and 3", "auto");
        };
        let Some(key) = data["situation"].as_str().and_then(situation::clean_key) else {
            return panel_err("That isn't a situation, or a ship's name can't be like that", "auto");
        };
        self.refresh();
        let mut rules = self.auto_json();
        let now = rules[&position].get(&key).cloned().unwrap_or(Json::Null);
        if data["was"] != now {
            return conflict(CHANGED);
        }
        let pid = &data["panel"];
        if pid.is_null() || pid == &json!("") {
            if let Some(o) = rules[&position].as_object_mut() {
                o.remove(&key);
            }
        } else {
            let Some(pid) = pid.as_str().filter(|p| self.docs.contains_key(*p)).map(String::from) else {
                return panel_err("That panel isn't in your library any more", "auto");
            };
            let mut ids = self.book.switch[&position].clone();
            if !ids.contains(&pid) {
                if ids.len() >= panel::MAX_ON_POSITION {
                    return panel_err(
                        format!(
                            "Position {position} already has {} panels. Take one off first",
                            panel::MAX_ON_POSITION
                        ),
                        "auto",
                    );
                }
                ids.push(pid.clone());
                let mut positions = self.book.switch_json();
                positions[&position] = json!(ids);
                self.save_switch(&positions)?;
            }
            rules[&position][&key] = json!(pid);
        }
        let ids = self.ids();
        self.book.store.save_auto(&rules, &ids)?;
        self.refresh();
        Ok(self.changes())
    }

    /// Choose what one of the MFD's other controls does, or None for its usual job. Saved straight away.
    pub fn set_control(&mut self, data: &Json) -> Reply {
        let Some(control) =
            data["control"].as_str().filter(|c| panel::CONTROLS.iter().any(|x| x.0 == *c)).map(String::from)
        else {
            return panel_err("That isn't one of the MFD's controls", "controls");
        };
        self.refresh();
        let mut rules = self.book.controls.clone();
        if data["was"] != rules.get(&control).cloned().unwrap_or(Json::Null) {
            return conflict(CHANGED);
        }
        if data["job"].is_null() {
            if let Some(o) = rules.as_object_mut() {
                o.remove(&control);
            }
        } else {
            rules[&control] = panel::clean_control(&data["job"], &format!("control {control}"))?;
        }
        self.book.store.save_controls(&rules)?;
        self.refresh();
        self.stamp += 1;
        Ok(self.changes())
    }

    // ---- a backup: your whole setup in one file ----

    /// Your saved panels, the switch, the panels that change by themselves, the other controls, your color sets and the
    /// editor's own settings. app_settings: what the MFD app says its settings are, if it's running.
    pub fn backup(&mut self, app_settings: &Json) -> Reply {
        let (y, mo, d, h, mi, _, _) = util::local_now();
        let panels: serde_json::Map<String, Json> =
            self.ordered().iter().map(|(k, d)| ((*k).clone(), d.saved.clone())).collect();
        let mut out = json!({"sc_mfd_backup": panel::BACKUP, "made": format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"),
                             "app": env!("CARGO_PKG_VERSION"), "panels": panels, "switch": self.book.switch_json(),
                             "auto": self.auto_json(), "controls": self.book.controls, "colors": self.sets, "editor": self.settings});
        if self.book.store.original_path.exists() {
            out["original"] = self.first.clone();
        }
        if let Some(s) = app_settings.as_object() {
            out["settings"] = Json::Object(
                panel::BACKUP_SETTINGS.iter().filter_map(|k| s.get(*k).map(|v| (k.to_string(), v.clone()))).collect(),
            );
        }
        Ok(out)
    }

    /// Replace your setup with a backup's. With "check", it only says what's in the backup. All of it is checked before
    /// anything changes, and what you have now is kept first, as a backup of its own in older/.
    pub fn restore(&mut self, data: &Json, app_settings: &Json) -> Reply {
        let plan = panel::clean_backup(&data["backup"])?;
        let names: Vec<Json> =
            plan["panels"].as_object().map(|m| m.values().map(|p| p["name"].clone()).collect()).unwrap_or_default();
        if data["check"] == json!(true) {
            let has = plan["commands"].as_array().map(|c| !c.is_empty()).unwrap_or(false);
            return Ok(
                json!({"restore": {"made": plan["made"], "app": plan["app"], "settings": has, "panels": names}}),
            );
        }
        self.refresh();
        let ids: Vec<String> = plan["panels"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let now = serde_json::to_vec_pretty(&self.backup(app_settings)?).unwrap_or_default();
        let kept = self.book.store.keep("backup before restore", &|new: &Path| panel::write_new(new, &now))?;
        let store = self.book.store.clone();
        for (pid, p) in plan["panels"].as_object().into_iter().flatten() {
            store.save(p, pid)?;
        }
        store.save_switch(&plan["switch"], &ids)?;
        store.save_auto(&plan["auto"], &ids)?;
        store.save_controls(&plan["controls"])?;
        self.sets = store.save_sets(&plan["colors"])?;
        for pid in store.ids().into_iter().filter(|p| !ids.contains(p)) {
            store.delete(&pid)?;
        }
        if !plan["original"].is_null() && !store.original_path.exists() {
            if let Some(dir) = store.original_path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            panel::write(&store.original_path, &plan["original"])?;
            self.first = plan["original"].clone();
        }
        if let Ok(rd) = std::fs::read_dir(&store.drafts) {
            for f in rd.flatten() {
                if f.path().extension().map(|e| e == "json").unwrap_or(false) {
                    let _ = std::fs::remove_file(f.path()); // unsaved changes belonged to the setup that's been replaced
                }
            }
        }
        self.use_settings(&plan["editor"]);
        panel::write(&self.settings_path, &self.settings)?;
        self.book.refresh();
        self.docs.clear();
        for (pid, p) in self.book.panels.clone() {
            let rev = self.next_rev();
            self.docs.insert(pid, Doc::new(p, rev));
        }
        self.deleted = store.deleted(10);
        self.removed.clear();
        self.spread.clear();
        self.position = "1".into();
        self.book.visiting = None;
        self.shown = None;
        self.update_names();
        self.show_current(false);
        log::info!("restored a backup with {} panels (what was here before is in older/{kept})", ids.len());
        let mut out = self.changes();
        out["commands"] = plan["commands"].clone();
        out["settings"] = self.settings.clone();
        out["restored"] = json!({"kept": kept, "panels": ids.len()});
        Ok(out)
    }

    /// The ships you've sat in, newest first, as the MFD app remembers them in state.json.
    fn ships(&mut self) -> Vec<String> {
        let path = self.book.store.folder.join("state.json");
        let Ok(stamp) = std::fs::metadata(&path).and_then(|m| m.modified()) else { return vec![] };
        if Some(stamp) != self.ships_seen.0 {
            let found: Vec<String> = util::read_json(&path)
                .and_then(|d| d["ships"].as_array().cloned())
                .map(|a| a.iter().filter_map(|s| s.as_str().and_then(situation::ship_name)).take(20).collect())
                .unwrap_or_default();
            self.ships_seen = (Some(stamp), found);
        }
        self.ships_seen.1.clone()
    }

    fn refresh(&mut self) {
        let before = self.book.panels.clone();
        if self.book.refresh() {
            self.follow(&before);
        }
    }

    fn save_switch(&mut self, positions: &Json) -> Result<(), Fail> {
        let ids = self.ids();
        self.book.store.save_switch(positions, &ids)?;
        self.refresh();
        Ok(())
    }

    /// This name, or with a number after it if another panel already has it.
    fn free_name(&self, name: &str) -> String {
        let used: Vec<String> = self.docs.values().map(|d| name_of(&d.draft)).collect();
        let (base, mut name, mut n) = (name.to_string(), name.to_string(), 1);
        while used.contains(&name) {
            n += 1;
            let digits = n.to_string().len();
            let keep: String = base.chars().take(panel::MAX_PANEL_NAME.saturating_sub(digits + 1)).collect();
            name = format!("{} {n}", keep.trim_end());
        }
        name
    }

    /// Add a panel to your library and open it. position: also put it there, instead of "instead" or at the end.
    pub fn add_panel(&mut self, data: &Json) -> Reply {
        let kind = data["kind"].as_str().unwrap_or("");
        let pid0 = self.doc_for(Some(data), false)?;
        self.refresh();
        let draft = self.docs.get(&pid0).map(|d| d.draft.clone()).unwrap_or_else(panel::starter);
        let mut new = match kind {
            "blank" => panel::blank("PANEL", &draft),
            "copy" => draft,
            "original" => self.first.clone(),
            "usual" => panel::starter(),
            k => match k.strip_prefix("ready:").and_then(panel::ready_made) {
                Some(p) => p,
                None => return panel_err("That isn't a kind of panel", ""),
            },
        };
        let mut ids: Option<Vec<String>> = None;
        let position = data["position"].as_str().map(String::from);
        let instead = data["instead"].as_str().map(String::from);
        if !data["position"].is_null() {
            let Some(p) = position.clone().filter(|p| POSITIONS.contains(&p.as_str())) else {
                return panel_err("The switch has positions 1, 2 and 3", "switch");
            };
            let list = self.book.switch[&p].clone();
            if let Some(i) = &instead {
                if !list.contains(i) {
                    return conflict(SWITCH_CHANGED);
                }
            } else if list.len() >= panel::MAX_ON_POSITION {
                return panel_err(format!("A position can have {} panels at most", panel::MAX_ON_POSITION), "switch");
            }
            ids = Some(list);
        }
        if kind == "blank" {
            let id = self.book.store.new_id();
            let tail = id.rsplit('-').next().unwrap_or("").to_string();
            new["name"] = json!(format!("PANEL {tail}"));
        }
        let name = self.free_name(new["name"].as_str().unwrap_or("PANEL"));
        new["name"] = json!(name);
        let pid = self.book.store.add(&new)?;
        self.refresh();
        if let (Some(mut list), Some(p)) = (ids, position.clone()) {
            match &instead {
                None => list.push(pid.clone()),
                Some(i) => {
                    if let Some(at) = list.iter().position(|x| x == i) {
                        list[at] = pid.clone();
                    }
                }
            }
            let mut positions = self.book.switch_json();
            positions[&p] = json!(list);
            self.save_switch(&positions)?;
        }
        self.select_panel(&pid, position);
        let mut out = self.changes();
        out["added"] = json!(pid);
        Ok(out)
    }

    /// Take a panel out of your library. It's kept, with any unsaved changes, so it can be put back.
    pub fn delete_panel(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(&json!({"id": data["panel"]})), false)?;
        self.refresh();
        let only: Vec<String> =
            self.book.switch.iter().filter(|(_, ids)| **ids == [pid.clone()]).map(|(p, _)| p.clone()).collect();
        if !only.is_empty() {
            let name = name_of(&self.docs[&pid].draft);
            return panel_err(
                format!("{name} is the only panel on position {}. Put another one there first", only.join(" and ")),
                "switch",
            );
        }
        let where_: Vec<(String, usize)> = self
            .book
            .switch
            .iter()
            .filter_map(|(p, ids)| ids.iter().position(|x| *x == pid).map(|i| (p.clone(), i)))
            .collect();
        self.save_draft(&pid);
        if !where_.is_empty() {
            let positions = Json::Object(
                self.book
                    .switch
                    .iter()
                    .map(|(p, ids)| (p.clone(), json!(ids.iter().filter(|x| **x != pid).collect::<Vec<_>>())))
                    .collect(),
            );
            self.save_switch(&positions)?;
        }
        let kept = self.book.store.delete(&pid)?;
        self.removed.insert(kept.clone(), where_);
        self.deleted = self.book.store.deleted(10);
        self.refresh();
        self.show_current(false);
        let mut out = self.changes();
        out["file"] = json!(kept);
        Ok(out)
    }

    /// Put a deleted panel back in your library. If you deleted it since the editor opened, it also goes back where it
    /// was on the switch.
    pub fn restore_panel(&mut self, data: &Json) -> Reply {
        let kept = data["file"].as_str().unwrap_or("").to_string();
        let pid = self.book.store.restore(&kept)?;
        self.deleted = self.book.store.deleted(10);
        self.refresh();
        if let Some(where_) = self.removed.remove(&kept).filter(|w| !w.is_empty()) {
            let mut switch = self.book.switch.clone();
            for (p, index) in where_ {
                if let Some(list) = switch.get_mut(&p) {
                    if list.len() < panel::MAX_ON_POSITION {
                        list.insert(index.min(list.len()), pid.clone());
                    }
                }
            }
            let positions = Json::Object(switch.into_iter().map(|(k, v)| (k, json!(v))).collect());
            self.save_switch(&positions)?;
        }
        self.select_panel(&pid, None);
        let mut out = self.changes();
        out["added"] = json!(pid);
        Ok(out)
    }

    /// Use this panel's colors or style on all the others. You still have to save them.
    pub fn use_everywhere(&mut self, data: &Json) -> Reply {
        let pid = self.doc_for(Some(data), true)?;
        let Some(what) = data["what"].as_str().filter(|w| *w == "colors" || *w == "style").map(String::from) else {
            return panel_err("Only colors and style can be used on every panel", "");
        };
        self.spread.clear();
        let value = self.docs[&pid].draft[&what].clone();
        let others: Vec<String> = self.ordered().iter().map(|(k, _)| (*k).clone()).filter(|k| *k != pid).collect();
        for other in others {
            if self.docs[&other].draft[&what] != value {
                let mut d = self.docs[&other].draft.clone();
                d[&what] = value.clone();
                self.replace(&other, d);
                let rev = self.docs[&other].rev;
                self.spread.push((other, rev));
            }
        }
        let mut out = self.changes();
        out["count"] = json!(self.spread.len());
        Ok(out)
    }

    /// Undo that, except on any panel you've changed since.
    pub fn undo_everywhere(&mut self, _data: &Json) -> Reply {
        for (pid, rev) in std::mem::take(&mut self.spread) {
            if self.docs.get(&pid).map(|d| d.rev == rev).unwrap_or(false) {
                self.step_back(&pid);
            }
        }
        Ok(self.changes())
    }

    // ---- your own color sets: saved straight away, and separate from the panel ----

    fn set_list(&self) -> Vec<Json> {
        self.sets.as_array().cloned().unwrap_or_default()
    }

    /// Add a color set. With "replace", update the one that already has this name.
    pub fn save_set(&mut self, data: &Json) -> Reply {
        let name = panel::clean_set_name(&data["name"])?;
        let mut new = json!({"name": name, "colors": data["colors"]});
        let mut list = self.set_list();
        match self.set_at(&json!(name)) {
            Some(at) if data["replace"] == json!(true) => {
                new["name"] = list[at]["name"].clone();
                list[at] = new;
            }
            _ => list.push(new),
        }
        self.use_sets(list)?;
        Ok(self.changes())
    }

    pub fn rename_set(&mut self, data: &Json) -> Reply {
        let at = self.set_at(&data["name"]);
        let to = panel::clean_set_name(&data["to"])?;
        if let Some(at) = at {
            let mut list = self.set_list();
            list[at]["name"] = json!(to);
            self.use_sets(list)?;
        }
        Ok(self.changes())
    }

    pub fn delete_set(&mut self, data: &Json) -> Reply {
        if let Some(at) = self.set_at(&data["name"]) {
            let mut list = self.set_list();
            list.remove(at);
            self.use_sets(list)?;
        }
        Ok(self.changes())
    }

    fn use_sets(&mut self, sets: Vec<Json>) -> Result<(), Fail> {
        self.sets = self.book.store.save_sets(&Json::Array(sets))?;
        self.stamp += 1;
        Ok(())
    }

    fn set_at(&self, name: &Json) -> Option<usize> {
        let name = name.as_str()?.to_lowercase();
        self.set_list().iter().position(|s| s["name"].as_str().map(|n| n.to_lowercase() == name).unwrap_or(false))
    }

    // ---- the editor's own settings ----

    /// Use whichever of the editor's own settings are in data. Anything that isn't right is left as it was.
    fn use_settings(&mut self, data: &Json) {
        if let Some(v) = data.get("joystick") {
            let ok = v.is_null() || (v.is_number() && v.as_f64().map(|x| (0.3..=1.0).contains(&x)).unwrap_or(false));
            if ok {
                self.settings["joystick"] = v.clone();
            }
        }
        if let Some(b) = data.get("keys_checked").and_then(|v| v.as_bool()) {
            self.settings["keys_checked"] = json!(b);
        }
    }

    pub fn save_settings(&mut self, data: &Json) -> Reply {
        self.use_settings(data);
        panel::write(&self.settings_path, &self.settings)?;
        Ok(json!({"settings": self.settings}))
    }

    // ---- what the page needs ----

    /// Everything that can change.
    pub fn changes(&mut self) -> Json {
        let (labels, notes) = self.preview.labels();
        let ships = self.ships();
        let cur = self.current();
        let doc = &self.docs[&cur];
        let library: Vec<Json> = self
            .ordered()
            .iter()
            .map(|(k, d)| json!({"id": k, "name": name_of(&d.draft), "unsaved": d.draft != d.saved}))
            .collect();
        let all: BTreeMap<String, Json> = self.docs.iter().map(|(k, d)| (k.clone(), d.draft.clone())).collect();
        let mut all_notes = panel::check(&doc.draft, Some(&all));
        all_notes.extend(notes);
        let can_show: Vec<&str> = SITUATIONS.iter().map(|s| s.0).filter(|n| self.preview.can_show(n)).collect();
        let widgets = &doc.draft["widgets"];
        let mut pretty = serde_json::Map::new();
        for b in doc.draft["buttons"].as_object().into_iter().flatten().map(|(_, b)| b) {
            for c in panel::combos(b).into_iter().filter(|c| !c.is_empty()) {
                pretty.insert(c.clone(), json!(panel::pretty(&c)));
            }
        }
        json!({"stamp": self.stamp, "id": cur, "rev": doc.rev, "panel": doc.draft, "unsaved": doc.draft != doc.saved,
               "can_undo": !doc.undo_list.is_empty(), "can_redo": !doc.redo_list.is_empty(), "labels": labels, "sets": self.sets,
               "library": library, "switch": self.book.switch_json(), "position": self.position, "at": self.book.current,
               "deleted": self.deleted, "auto": self.auto_json(), "ships": ships, "controls": self.book.controls,
               "notes": all_notes, "can_show": can_show,
               "layout": {"places": self.preview.widget_places(), "room": layout::room(widgets), "fits": layout::where_fits(widgets)},
               "pretty": pretty})
    }

    pub fn everything(&mut self) -> Json {
        let message = std::mem::take(&mut self.message);
        let mut out = self.changes();
        let pairs = |l: &[(&str, &str)]| -> Json { l.iter().map(|(a, b)| json!([a, b])).collect() };
        let kinds: serde_json::Map<String, Json> = layout::KINDS
            .iter()
            .map(|k| {
                (
                    k.name.to_string(),
                    json!({"title": k.title, "about": k.about, "group": k.group, "height": k.height, "width": k.width,
                                             "space": k.space, "areas": k.areas, "most": k.most, "fills": k.fills}),
                )
            })
            .collect();
        let areas: serde_json::Map<String, Json> = layout::AREAS
            .iter()
            .map(|a| (a.name.to_string(), json!({"title": a.title, "start": a.start, "end": a.end, "width": a.width})))
            .collect();
        let new: serde_json::Map<String, Json> =
            layout::KINDS.iter().map(|k| (k.name.to_string(), layout::new(k.name))).collect();
        let parts = json!({"status": pairs(&layout::STATUS_PARTS), "flight": pairs(&layout::FLIGHT_PARTS), "vitals": pairs(&layout::VITALS_PARTS)});
        let style_choices: serde_json::Map<String, Json> =
            styles::CHOICES.iter().map(|(k, c)| (k.to_string(), pairs(c))).collect();
        let states: serde_json::Map<String, Json> =
            panel::STATES.iter().map(|(k, t, d)| (k.to_string(), json!({"title": t, "does": d}))).collect();
        let colors: serde_json::Map<String, Json> =
            panel::COLORS.iter().map(|(k, t, u)| (k.to_string(), json!({"title": t, "use": u}))).collect();
        let controls: serde_json::Map<String, Json> =
            panel::CONTROLS.iter().map(|(k, t, u)| (k.to_string(), json!({"title": t, "usual": u}))).collect();
        let jobs: serde_json::Map<String, Json> = panel::JOBS.iter().map(|(k, t)| (k.to_string(), json!(t))).collect();
        let situations: serde_json::Map<String, Json> =
            SITUATIONS.iter().map(|(k, t, _)| (k.to_string(), json!(t))).collect();
        let modifiers: Vec<Json> = MODIFIERS.iter().map(|k| json!([k, panel::key_name(k)])).collect();
        let key_list: Vec<Json> = keys::SCAN
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| !MODIFIERS.contains(k))
            .map(|k| json!([k, panel::key_name(k)]))
            .collect();
        let extra = json!({
            "message": message, "size": self.preview.area().w, "places": self.preview.places(),
            "presets": panel::presets(), "styles": style_choices, "themes": panel::themes(), "states": states, "colors": colors,
            "original_colors": self.first["colors"], "settings": self.settings,
            "started_with_example": !self.book.store.original_path.exists(), "all_ships": self.all_ships,
            "ready_made": panel::READY_MADE.iter().map(|(id, name, about, _)| json!([id, name, about])).collect::<Vec<_>>(),
            "views": crate::views::VIEWS.iter().map(|(id, _, about)| json!([id, about])).collect::<Vec<_>>(),
            "widgets": {"kinds": kinds, "areas": areas, "new": new, "parts": parts, "server": pairs(&layout::SERVER_SHOWS),
                        "hangar_times": pairs(&layout::HANGAR_TIMES), "note_colors": pairs(&layout::NOTE_COLORS),
                        "assists": pairs(&layout::ASSISTS), "usual": self.usual, "default": layout::default(),
                        "max_minutes": layout::MAX_MINUTES, "note_letters": layout::NOTE_LETTERS},
            "situations": situations, "view": self.preview.defaults,
            "control_info": {"controls": controls, "jobs": jobs},
            "limits": {"lines": panel::MAX_LINES, "line": panel::MAX_LINE, "name": panel::MAX_NAME, "choices": panel::MAX_CHOICES,
                       "set_name": panel::MAX_SET_NAME, "panels": panel::MAX_PANELS, "panel_name": panel::MAX_PANEL_NAME,
                       "on_position": panel::MAX_ON_POSITION, "ship_rules": panel::MAX_SHIP_RULES,
                       "ship_name": situation::MAX_SHIP_NAME, "ships_in_rule": situation::MAX_SHIPS_IN_RULE},
            "modifiers": modifiers, "keys": key_list,
        });
        for (k, v) in extra.as_object().unwrap() {
            out[k] = v.clone();
        }
        out
    }

    pub fn show(&mut self, data: &Json) -> Reply {
        if let Some(b) = data["button"].as_str() {
            self.preview.show_button(b);
        } else if let Some(s) = data["situation"].as_str() {
            self.preview.use_alerts(&data["alerts"]); // (the Settings tab: the style you've just chosen)
            self.preview.use_link(&data["link"]);
            self.preview.use_power_down(&data["power_down"]);
            self.preview.show(s);
        }
        Ok(json!({}))
    }

    pub fn press(&mut self, data: &Json) -> Reply {
        if let (Some(b), Some(down)) = (data["button"].as_str(), data["down"].as_bool()) {
            self.preview.press(b, down, true);
        }
        Ok(json!({}))
    }

    /// Show the clock in the preview as the MFD app does: "12h" or "24h".
    pub fn use_clock(&mut self, style: &str) -> Reply {
        if style == "12h" || style == "24h" {
            self.preview.app.c.cfg["display"]["clock"] = json!(style);
        }
        Ok(json!({}))
    }

    pub fn let_go(&mut self, _data: &Json) -> Reply {
        self.preview.let_go();
        Ok(json!({}))
    }

    pub fn set_mode(&mut self, data: &Json) -> Reply {
        if let Some(m) = data["mode"].as_str().filter(|m| (*m == "edit" || *m == "try") && *m != self.mode) {
            self.mode = m.to_string();
            self.preview.let_go();
        }
        Ok(json!({}))
    }

    /// A button on the MFD itself, while the preview is on it: choose it here, or try it.
    pub fn mfd_button(&mut self, data: &Json) -> Reply {
        let (Some(key), Some(down)) = (data["button"].as_str(), data["down"].as_bool()) else { return Ok(json!({})) };
        if self.preview.places().get(key).is_none() {
            return Ok(json!({}));
        }
        if self.mode == "try" {
            self.preview.press(key, down, true);
        } else if down {
            self.picked = (self.picked.0 + 1, key.to_string());
        }
        Ok(json!({}))
    }

    /// The MFD's 1/2/3 switch, while the preview is on the MFD.
    pub fn mfd_position(&mut self, data: &Json) -> Reply {
        if let Some(p) = data["position"].as_str().filter(|p| POSITIONS.contains(p)) {
            self.position = p.to_string();
            self.book.go(p);
            self.show_current(true);
        }
        Ok(json!({}))
    }

    /// SYM on the MFD, while the preview is on it.
    pub fn mfd_step(&mut self, data: &Json) -> Reply {
        if let Some(by) = data["by"].as_i64().filter(|b| *b == -1 || *b == 1) {
            if data["by"].is_i64() {
                let pos = self.position.clone();
                self.book.step(&pos, by as i32);
                self.show_current(true);
            }
        }
        Ok(json!({}))
    }

    pub fn view(&mut self, data: &Json) -> Reply {
        self.preview.view(&data["glow"], &data["brightness"]);
        Ok(json!({}))
    }

    /// How to show a key combo, or a PanelError if it can't be used.
    pub fn pretty(&mut self, data: &Json) -> Reply {
        let combo = panel::combo(&data["keys"], "keys")?;
        Ok(json!({"keys": combo, "pretty": panel::pretty(&combo)}))
    }

    pub fn pictures(&mut self, kind: &str) -> Reply {
        if kind == "widgets" {
            return Ok(self.preview.widget_pictures());
        }
        Ok(if styles::choices(kind).is_some() { self.preview.pictures(kind) } else { json!({}) })
    }

    /// One of the page's requests, by its address.
    fn post(&mut self, path: &str, data: &Json) -> Option<Reply> {
        Some(match path {
            "/api/panel" => self.change(data),
            "/api/undo" => self.undo(data),
            "/api/redo" => self.redo(data),
            "/api/save" => self.save(data),
            "/api/save-all" => self.save_all(data),
            "/api/discard" => self.discard(data),
            "/api/select" => self.select(data),
            "/api/switch" => self.set_switch(data),
            "/api/auto" => self.set_auto(data),
            "/api/controls" => self.set_control(data),
            "/api/library/add" => self.add_panel(data),
            "/api/library/delete" => self.delete_panel(data),
            "/api/library/restore" => self.restore_panel(data),
            "/api/everywhere" => self.use_everywhere(data),
            "/api/everywhere/undo" => self.undo_everywhere(data),
            "/api/show" => self.show(data),
            "/api/press" => self.press(data),
            "/api/let-go" => self.let_go(data),
            "/api/view" => self.view(data),
            "/api/pretty" => self.pretty(data),
            "/api/mode" => self.set_mode(data),
            "/api/settings" => self.save_settings(data),
            "/api/sets/save" => self.save_set(data),
            "/api/sets/rename" => self.rename_set(data),
            "/api/sets/delete" => self.delete_set(data),
            "/api/mfd/button" => self.mfd_button(data),
            "/api/mfd/position" => self.mfd_position(data),
            "/api/mfd/step" => self.mfd_step(data),
            _ => return None,
        })
    }
}

fn name_of(panel: &Json) -> String {
    panel["name"].as_str().unwrap_or("").to_string()
}

const POSTS: [&str; 25] = [
    "/api/panel",
    "/api/undo",
    "/api/redo",
    "/api/save",
    "/api/save-all",
    "/api/discard",
    "/api/select",
    "/api/switch",
    "/api/auto",
    "/api/controls",
    "/api/library/add",
    "/api/library/delete",
    "/api/library/restore",
    "/api/everywhere",
    "/api/everywhere/undo",
    "/api/show",
    "/api/press",
    "/api/let-go",
    "/api/view",
    "/api/pretty",
    "/api/mode",
    "/api/settings",
    "/api/sets/save",
    "/api/sets/rename",
    "/api/sets/delete",
];
const FROM_MFD: [&str; 3] = ["/api/mfd/button", "/api/mfd/position", "/api/mfd/step"];
const OTHER_POSTS: [&str; 5] = ["/api/mfd/show", "/api/stop", "/api/app", "/api/mfd/settings", "/api/restore"];

// ---- the main thread and the web server ----

type Work = Box<dyn FnOnce(&mut Session) -> Reply + Send>;

enum Job {
    Call(Work, Option<Sender<Reply>>),
    Wake,
}

/// What the main thread and the requests share. Only used with `news` locked.
struct News {
    no: u64,
    frame_no: u64,
    body: Arc<Vec<u8>>,
    status: String,
    size: i32,
    /// Show on MFD
    show: bool,
    /// when the MFD app last asked, and why it can't show it
    mfd_at: f64,
    mfd_blocked: String,
    /// the Settings tab: what the MFD app says, and what to send it
    app_state: Json,
    to_app: Vec<String>,
    page_at: f64,
    idle: f64,
    watched_at: f64,
    stopping: bool,
    clock: Option<String>,
}

struct Shared {
    news: Mutex<News>,
    cv: Condvar,
    key: String,
    hosts: Vec<String>,
    jobs: Mutex<Sender<Job>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, News> {
        self.news.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, job: Job) {
        let _ = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(job);
    }

    /// Run something in the main thread and wait for its result.
    fn call(&self, work: Work) -> Reply {
        let (tx, rx) = mpsc::channel();
        self.send(Job::Call(work, Some(tx)));
        rx.recv_timeout(Duration::from_secs_f64(CALL_TIMEOUT_S)).unwrap_or(Err(Fail::Busy))
    }

    /// The page wants pictures.
    fn watch(&self) {
        let asleep = {
            let mut n = self.lock();
            let asleep = util::mono() - n.watched_at > WATCHED_S;
            n.watched_at = util::mono();
            asleep
        };
        if asleep {
            self.send(Job::Wake);
        }
    }

    /// "closed" (the MFD app isn't running), why it can't show the preview, "ready" or "showing".
    fn mfd_of(n: &News) -> String {
        if util::mono() - n.mfd_at > MFD_GONE_S {
            return "closed".into();
        }
        if !n.mfd_blocked.is_empty() {
            return n.mfd_blocked.clone();
        }
        if n.show { "showing" } else { "ready" }.into()
    }

    fn mfd(&self) -> String {
        Self::mfd_of(&self.lock())
    }

    fn set_show_locked(&self, n: &mut News, on: bool) -> bool {
        let m = Self::mfd_of(n);
        let on = on && (m == "ready" || m == "showing");
        let changed = on != n.show;
        n.show = on;
        if changed {
            log::info!("Show on MFD: {}", if on { "on" } else { "off" });
            self.cv.notify_all();
        }
        changed && !on
    }

    fn set_show(&self, on: bool) -> Json {
        let let_go = {
            let mut n = self.lock();
            self.set_show_locked(&mut n, on)
        };
        if let_go {
            self.send(Job::Call(Box::new(|s: &mut Session| s.let_go(&json!({}))), None));
            // nothing stays pressed
        }
        json!({"mfd": self.mfd()})
    }

    fn check_mfd(&self) {
        let let_go = {
            let mut n = self.lock();
            let gone = util::mono() - n.page_at > PAGE_GONE_S;
            n.show && (gone || Self::mfd_of(&n) != "showing") && self.set_show_locked(&mut n, false)
        };
        if let_go {
            self.send(Job::Call(Box::new(|s: &mut Session| s.let_go(&json!({}))), None));
        }
    }

    /// The MFD app asks for the preview: (its number, the picture), or None if it shouldn't be shown. There's no
    /// picture if the MFD already has it.
    fn mfd_picture(&self, blocked: &str, have: i64) -> Option<(u64, Arc<Vec<u8>>, bool)> {
        {
            let mut n = self.lock();
            n.mfd_at = util::mono();
            n.mfd_blocked = if MFD_BLOCKED.contains(&blocked) {
                blocked.to_string()
            } else if blocked.is_empty() {
                String::new()
            } else {
                "setup".into()
            };
            if !n.mfd_blocked.is_empty() && n.show {
                let _ = self.set_show_locked(&mut n, false);
            }
            if !n.show {
                let (n2, _) = self
                    .cv
                    .wait_timeout_while(n, Duration::from_secs_f64(MFD_WAIT_S), |n| {
                        !(n.stopping || n.show || !n.to_app.is_empty())
                    })
                    .unwrap();
                n = n2;
                if !n.show {
                    return None; // (a setting to send)
                }
            }
        }
        self.watch();
        let n = self.lock();
        let (mut n, _) = self
            .cv
            .wait_timeout_while(n, Duration::from_secs_f64(MFD_WAIT_S), |n| {
                !(n.stopping || !n.show || (!n.body.is_empty() && n.frame_no as i64 != have) || !n.to_app.is_empty())
            })
            .unwrap();
        n.mfd_at = util::mono();
        if n.stopping || !n.show || n.body.is_empty() {
            return None;
        }
        Some((n.frame_no, n.body.clone(), have == n.frame_no as i64))
    }

    /// What the MFD app says its settings are. None while it isn't running, because then they can't be changed.
    fn app(&self) -> Json {
        let n = self.lock();
        let mfd = Self::mfd_of(&n);
        let settings = if mfd == "closed" { Json::Null } else { n.app_state.clone() };
        json!({"mfd": mfd, "settings": settings})
    }

    fn take_app_state(&self, data: Json) -> Json {
        let clock = data["clock"].as_str().filter(|c| *c == "12h" || *c == "24h").map(String::from);
        let changed = {
            let mut n = self.lock();
            n.app_state = data;
            let changed = clock.is_some() && clock != n.clock;
            if changed {
                n.clock = clock.clone();
            }
            changed
        };
        if changed {
            // the preview's clock follows the MFD's
            let c = clock.unwrap();
            self.send(Job::Call(Box::new(move |s: &mut Session| s.use_clock(&c)), None));
        }
        json!({})
    }

    /// A setting chosen on the page, such as "flash:50", for the MFD app. It checks it again. None if it isn't a
    /// setting, false if the app isn't running.
    fn to_app_command(&self, data: &Json) -> Option<bool> {
        let command = data["command"].as_str().filter(|c| mirror::usable(c))?;
        let mut n = self.lock();
        if Self::mfd_of(&n) == "closed" {
            return Some(false);
        }
        if n.to_app.len() < MAX_COMMANDS {
            n.to_app.push(command.to_string());
        }
        self.cv.notify_all(); // the MFD app gets it with its next picture, without waiting
        Some(true)
    }

    /// After a restore: give the backup's settings to the MFD app, if it's running. It checks each one.
    fn hand_over(&self, mut reply: Json) -> Json {
        if let Some(cmds) = reply.as_object_mut().and_then(|o| o.remove("commands")) {
            let commands: Vec<String> = cmds
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str())
                .filter(|c| mirror::usable(c))
                .take(MAX_COMMANDS)
                .map(String::from)
                .collect();
            let running = {
                let mut n = self.lock();
                let running = Self::mfd_of(&n) != "closed";
                if running && !commands.is_empty() {
                    n.to_app.extend(commands.iter().cloned());
                    let extra = n.to_app.len().saturating_sub(MAX_COMMANDS);
                    n.to_app.drain(..extra);
                    self.cv.notify_all();
                }
                running
            };
            reply["settings_sent"] = json!(running && !commands.is_empty());
            reply["settings_in_backup"] = json!(!commands.is_empty());
        }
        reply
    }

    fn take_commands(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().to_app)
    }

    fn stop(&self) {
        self.lock().stopping = true;
        self.cv.notify_all();
        self.send(Job::Wake);
    }

    /// Wait for something new: (number, picture's number, status, picture, the page already has it), or None.
    fn next_frame(&self, after: i64, have: i64) -> Option<(u64, u64, String, Arc<Vec<u8>>, bool)> {
        let end = util::mono() + WAIT_S;
        loop {
            self.watch(); // it's still watching, even if nothing has moved for a while
            let left = (end - util::mono()).max(0.0);
            let n = self.lock();
            let (n, _) = self
                .cv
                .wait_timeout_while(n, Duration::from_secs_f64(left.min(WATCHED_S / 3.0)), |n| {
                    !(n.stopping || (n.no != 0 && n.no as i64 != after))
                })
                .unwrap();
            if n.stopping {
                return None;
            }
            if n.no != 0 && n.no as i64 != after {
                return Some((n.no, n.frame_no, n.status.clone(), n.body.clone(), have == n.frame_no as i64));
            }
            drop(n);
            if left <= WATCHED_S / 3.0 {
                return None;
            }
        }
    }
}

fn gzip(data: &[u8]) -> Vec<u8> {
    use flate2::write::GzEncoder;
    use std::io::Write;
    let mut e = GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// Runs the preview in the main thread, and answers the page from others.
struct Editor {
    shared: Arc<Shared>,
    jobs: Receiver<Job>,
    session: Session,
    server: Arc<tiny_http::Server>,
    port: u16,
}

impl Editor {
    fn draw(&mut self, dt: f64) {
        let p = &mut self.session.preview;
        let changed = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.tick(dt))) {
            Ok(c) => c,
            Err(_) => {
                log::error!("the preview had a problem, so it went back to flying");
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.show("flying")));
                return;
            }
        };
        let mut status = p.status();
        status["mfd"] = json!(self.shared.mfd());
        status["picked"] = json!([self.session.picked.0, self.session.picked.1]);
        status["stamp"] = json!(self.session.stamp);
        let status = status.to_string();
        let (same_status, no_body) = {
            let n = self.shared.lock();
            (n.status == status, n.body.is_empty())
        };
        if changed || !same_status || no_body {
            let body = if changed || no_body { Some(Arc::new(gzip(&p.frame))) } else { None };
            let mut n = self.shared.lock();
            if let Some(b) = body {
                n.body = b;
            }
            n.status = status;
            n.frame_no = p.frame_no;
            n.size = p.area().w;
            n.no += 1;
            self.shared.cv.notify_all();
        }
    }

    fn do_jobs(&mut self, wait: f64) {
        let first = if wait > 0.0 {
            self.jobs.recv_timeout(Duration::from_secs_f64(wait)).ok()
        } else {
            self.jobs.try_recv().ok()
        };
        let mut job = first;
        while let Some(j) = job {
            if let Job::Call(work, reply) = j {
                let s = &mut self.session;
                let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(s))) {
                    Ok(r) => r,
                    Err(_) => Err(Fail::Save("Something went wrong. Details are in my-setup\\editor.log.".into())),
                };
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            job = self.jobs.try_recv().ok();
        }
    }

    fn run(&mut self) {
        let srv = self.server.clone();
        let shared = self.shared.clone();
        std::thread::Builder::new()
            .name("web".into())
            .spawn(move || {
                // one thread per request, but only so many at once: the page makes a handful, and anything more is
                // turned away rather than letting threads pile up
                let live = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                for req in srv.incoming_requests() {
                    if live.load(std::sync::atomic::Ordering::SeqCst) >= MAX_REQUESTS {
                        refuse(req, 503, "The editor is busy. Try again.");
                        continue;
                    }
                    let (shared, live) = (shared.clone(), live.clone());
                    live.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let spawned = std::thread::Builder::new().name("web request".into()).spawn(move || {
                        handle(&shared, req);
                        live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    });
                    if spawned.is_err() {
                        log::warn!("the editor couldn't start a thread for a request");
                    }
                }
            })
            .ok();
        let (mut last, mut due) = (util::mono(), util::mono());
        loop {
            if self.shared.lock().stopping {
                break;
            }
            let now = util::mono();
            let watched = now - self.shared.lock().watched_at < WATCHED_S;
            self.do_jobs(if watched { (due - now).max(0.0) } else { 0.5 });
            let now = util::mono();
            self.session.tick();
            self.shared.check_mfd();
            let (watched_at, page_at, show) = {
                let n = self.shared.lock();
                (n.watched_at, n.page_at, n.show)
            };
            if now - watched_at < WATCHED_S {
                if now >= due {
                    self.draw(now - last);
                    last = now;
                    due = (due + 1.0 / FPS).max(now);
                }
                if now - page_at < WATCHED_S || show {
                    self.shared.lock().idle = 0.0;
                }
            } else {
                let mut n = self.shared.lock();
                n.idle += (now - last).min(5.0); // time asleep doesn't count
                last = now;
                due = now;
                if n.idle > IDLE_STOP_S {
                    log::info!("nothing has used the editor for a while, so it's closing");
                    break;
                }
            }
        }
        self.session.save_drafts();
        self.shared.stop();
        self.server.unblock();
        self.session.preview.close();
    }
}

// ---- requests ----

fn header<'a>(req: &'a tiny_http::Request, name: &str) -> Vec<&'a str> {
    req.headers()
        .iter()
        .filter(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
        .collect()
}

fn first_header<'a>(req: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    header(req, name).into_iter().next()
}

fn h(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a header")
}

fn send(req: tiny_http::Request, status: u16, body: Vec<u8>, kind: &str, extra: Vec<(String, String)>) {
    let mut r = tiny_http::Response::from_data(body).with_status_code(status);
    for (n, v) in [
        ("Content-Type", kind),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("Cross-Origin-Opener-Policy", "same-origin"),
        ("X-Frame-Options", "DENY"),
        (
            "Content-Security-Policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'none'",
        ),
    ] {
        r.add_header(h(n, v));
    }
    for (n, v) in extra {
        r.add_header(h(&n, &v));
    }
    let _ = req.respond(r);
}

fn send_json(req: tiny_http::Request, status: u16, data: &Json) {
    send(req, status, data.to_string().into_bytes(), "application/json", vec![]);
}

fn refuse(req: tiny_http::Request, status: u16, text: &str) {
    let r = tiny_http::Response::from_data(json!({"error": text}).to_string().into_bytes())
        .with_status_code(status)
        .with_header(h("Content-Type", "application/json"))
        .with_header(h("Cache-Control", "no-store"))
        .with_header(h("X-Content-Type-Options", "nosniff"));
    let _ = req.respond(r);
}

fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Only this page, on this PC, with this run's key.
fn allowed(shared: &Shared, req: &tiny_http::Request, api: bool) -> Result<(), (u16, &'static str)> {
    let hosts = header(req, "Host");
    if hosts.len() != 1 || !shared.hosts.contains(&hosts[0].to_lowercase()) {
        return Err((403, "That address can't be used")); // stops DNS rebinding
    }
    if !api {
        return Ok(());
    }
    let origin_ok = first_header(req, "Origin")
        .map(|o| shared.hosts.iter().any(|h| o.to_lowercase() == format!("http://{h}")))
        .unwrap_or(true);
    let site = first_header(req, "Sec-Fetch-Site").unwrap_or("same-origin");
    if !origin_ok || !(site == "same-origin" || site == "none") {
        return Err((403, "Other websites can't use the editor"));
    }
    let key = first_header(req, "X-Editor-Key").unwrap_or("");
    if !same(key.as_bytes(), shared.key.as_bytes()) {
        return Err((403, "Open the editor from the MFD app's tray menu"));
    }
    if first_header(req, "X-From") != Some("mfd") {
        let mut n = shared.lock();
        n.page_at = util::mono();
        n.idle = 0.0;
    }
    Ok(())
}

fn query(url: &str) -> BTreeMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| {
            q.split('&')
                .filter_map(|kv| kv.split_once('=').or(Some((kv, ""))))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn run_reply(req: tiny_http::Request, r: Reply, then: Option<&dyn Fn(Json) -> Json>) {
    match r {
        Ok(v) => send_json(req, 200, &then.map(|f| f(v.clone())).unwrap_or(v)),
        Err(Fail::Panel(e)) => send_json(req, 422, &json!({"error": e.message, "where": e.where_})),
        Err(Fail::Conflict(t)) => send_json(req, 409, &json!({"error": t})),
        Err(Fail::Busy) => send_json(req, 503, &json!({"error": "The editor is busy. Try again."})),
        Err(Fail::Save(e)) => {
            log::error!("couldn't save: {e}");
            send_json(req, 500, &json!({"error": format!("Windows couldn't save it: {e}")}))
        }
    }
}

fn handle(shared: &Arc<Shared>, mut req: tiny_http::Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let api = path.starts_with("/api/");
    let get = matches!(req.method(), tiny_http::Method::Get | tiny_http::Method::Head);
    let post = *req.method() == tiny_http::Method::Post;
    if let Err((code, text)) = allowed(shared, &req, api || post) {
        return refuse(req, code, text);
    }
    if get {
        if !api {
            let Some((_, name, kind)) = FILES.iter().find(|f| f.0 == path) else {
                return refuse(req, 404, "Not found");
            };
            let body = WEB.iter().find(|w| w.0 == *name).map(|w| w.1.to_vec()).unwrap_or_default();
            return send(req, 200, body, kind, vec![]);
        }
        let q = query(&url);
        let num = |name: &str| q.get(name).and_then(|v| v.parse::<i64>().ok()).unwrap_or(-1);
        match path.as_str() {
            "/api/frame" => match shared.next_frame(num("after"), num("have")) {
                None => send(req, 204, vec![], "application/octet-stream", vec![]),
                Some((no, frame_no, status, body, has_it)) => {
                    let mut extra = vec![
                        ("X-No".into(), no.to_string()),
                        ("X-Frame".into(), frame_no.to_string()),
                        ("X-Status".into(), status),
                    ];
                    let body = if has_it { vec![] } else { body.to_vec() };
                    if !body.is_empty() {
                        extra.push(("Content-Encoding".into(), "gzip".into()));
                    }
                    send(req, 200, body, "application/octet-stream", extra)
                }
            },
            "/api/pictures" => {
                let kind = q.get("kind").cloned().unwrap_or_default();
                let r = shared.call(Box::new(move |s: &mut Session| s.pictures(&kind)));
                run_reply(req, r, None)
            }
            "/api/mfd/picture" => {
                let blocked = q.get("blocked").cloned().unwrap_or_default();
                let new = shared.mfd_picture(&blocked, num("have"));
                let commands = shared.take_commands();
                let mut extra: Vec<(String, String)> = Vec::new();
                if !commands.is_empty() {
                    extra.push(("X-Commands".into(), json!(commands).to_string()));
                }
                match new {
                    None => {
                        extra.push(("X-Show".into(), "0".into()));
                        send(req, 200, vec![], "application/octet-stream", extra)
                    }
                    Some((frame_no, body, has_it)) => {
                        let size = shared.lock().size;
                        extra.extend([
                            ("X-Show".into(), "1".into()),
                            ("X-Frame".into(), frame_no.to_string()),
                            ("X-Size".into(), size.to_string()),
                        ]);
                        send(req, 200, if has_it { vec![] } else { body.to_vec() }, "application/octet-stream", extra)
                    }
                }
            }
            "/api/app" => send_json(req, 200, &shared.app()),
            "/api/backup" => {
                let settings = shared.app()["settings"].clone();
                let r = shared.call(Box::new(move |s: &mut Session| s.backup(&settings)));
                run_reply(req, r, None)
            }
            "/api/ping" => send_json(req, 200, &json!({"scmfd": true, "build": build()})),
            "/api/state" => {
                let r = shared.call(Box::new(|s: &mut Session| Ok(s.everything())));
                run_reply(req, r, None)
            }
            "/api/changes" => {
                let r = shared.call(Box::new(|s: &mut Session| Ok(s.changes())));
                run_reply(req, r, None)
            }
            _ => refuse(req, 404, "Not found"),
        }
        return;
    }
    if !post {
        return refuse(req, 405, "Not allowed");
    }
    if !(POSTS.contains(&path.as_str()) || FROM_MFD.contains(&path.as_str()) || OTHER_POSTS.contains(&path.as_str())) {
        return refuse(req, 404, "Not found");
    }
    let kind = first_header(&req, "Content-Type")
        .map(|c| c.split(';').next().unwrap_or("").trim().to_lowercase())
        .unwrap_or_default();
    if kind != "application/json" || first_header(&req, "Transfer-Encoding").is_some() {
        return refuse(req, 415, "That isn't something the editor understands");
    }
    let length = first_header(&req, "Content-Length").and_then(|l| l.trim().parse::<usize>().ok());
    let most = if path == "/api/restore" { MAX_RESTORE } else { MAX_BODY };
    let Some(length) = length.filter(|l| *l <= most) else { return refuse(req, 413, "That's too big") };
    let mut raw = Vec::with_capacity(length);
    if req.as_reader().take(length as u64).read_to_end(&mut raw).is_err() {
        return refuse(req, 400, "That isn't something the editor understands");
    }
    let data: Json = match serde_json::from_slice(&raw) {
        Ok(d @ Json::Object(_)) => d,
        _ => return refuse(req, 400, "That isn't something the editor understands"),
    };
    match path.as_str() {
        "/api/mfd/show" => send_json(req, 200, &shared.set_show(data["on"] == json!(true))),
        "/api/mfd/settings" => send_json(req, 200, &shared.take_app_state(data)),
        "/api/app" => match shared.to_app_command(&data) {
            None => send_json(req, 422, &json!({"error": "That isn't a setting the MFD app has."})),
            Some(true) => send_json(req, 200, &json!({"sent": true})),
            Some(false) => {
                send_json(req, 409, &json!({"error": "The MFD app isn't running, so its settings can't be changed."}))
            }
        },
        p if FROM_MFD.contains(&p) => {
            if shared.mfd() == "showing" {
                let p = p.to_string();
                let r = shared.call(Box::new(move |s: &mut Session| s.post(&p, &data).unwrap_or(Ok(json!({})))));
                run_reply(req, r, None)
            } else {
                send_json(req, 200, &json!({})) // the MFD's buttons only work here while the preview is on it
            }
        }
        "/api/restore" => {
            let settings = shared.app()["settings"].clone();
            let r = shared.call(Box::new(move |s: &mut Session| s.restore(&data, &settings)));
            let sh = shared.clone();
            run_reply(req, r, Some(&move |v| sh.hand_over(v)))
        }
        "/api/stop" => {
            send_json(req, 200, &json!({}));
            log::info!("a newer version of the editor is starting, so this one is closing");
            shared.stop();
        }
        p => {
            let p = p.to_string();
            let r = shared.call(Box::new(move |s: &mut Session| s.post(&p, &data).unwrap_or(Ok(json!({})))));
            run_reply(req, r, None)
        }
    }
}

// ---- the socket: nothing else can take over this port ----

fn listen(port: u16) -> std::io::Result<std::net::TcpListener> {
    use std::os::windows::io::FromRawSocket;
    use windows_sys::Win32::Networking::WinSock::*;
    unsafe {
        let mut wsa: WSADATA = std::mem::zeroed();
        WSAStartup(0x0202, &mut wsa);
        let s = socket(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP);
        if s == INVALID_SOCKET {
            return Err(std::io::Error::last_os_error());
        }
        let one: i32 = 1;
        setsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, &one as *const i32 as *const u8, 4);
        let mut addr: SOCKADDR_IN = std::mem::zeroed();
        addr.sin_family = AF_INET;
        addr.sin_port = port.to_be();
        addr.sin_addr.S_un.S_addr = u32::from_ne_bytes([127, 0, 0, 1]);
        if bind(s, &addr as *const SOCKADDR_IN as *const SOCKADDR, std::mem::size_of::<SOCKADDR_IN>() as i32) != 0
            || listen_raw(s) != 0
        {
            let e = std::io::Error::from_raw_os_error(WSAGetLastError());
            closesocket(s);
            return Err(e);
        }
        Ok(std::net::TcpListener::from_raw_socket(s as u64))
    }
}

unsafe fn listen_raw(s: windows_sys::Win32::Networking::WinSock::SOCKET) -> i32 {
    windows_sys::Win32::Networking::WinSock::listen(s, 128)
}

// ---- starting it ----

/// (settings, state) from a my-setup folder. Problems never stop the editor: it uses the defaults instead.
fn read_settings(folder: &Path) -> (Json, Json) {
    let mut out = Vec::new();
    for name in ["config.json", "state.json"] {
        let path = folder.join(name);
        let data = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => {
                log::warn!("couldn't read {name}, so the defaults are used: {e}");
                json!({})
            }
            Ok(t) => match serde_json::from_str::<Json>(t.trim_start_matches('\u{feff}')) {
                Ok(v) if v.is_object() => v,
                Ok(_) => json!({}),
                Err(e) => {
                    log::warn!("couldn't read {name}, so the defaults are used: {e}");
                    json!({})
                }
            },
        };
        out.push(data);
    }
    let state = out.pop().unwrap();
    (config::with_defaults(&out[0]), state)
}

/// Copy older settings into an empty my-setup folder, and use their panel as the one to start with.
fn start_from(old: &Path, folder: &Path) -> Result<Json, String> {
    let store = Store::new(folder);
    let raw = std::fs::read_to_string(old.join("config.json")).map_err(|e| e.to_string())?;
    let user: Json = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let panel = store.start_from(&config::merge(config::defaults(), &user)).map_err(|e| e.message)?;
    for name in ["config.json", "state.json"] {
        if old.join(name).exists() && !folder.join(name).exists() {
            let _ = std::fs::copy(old.join(name), folder.join(name));
        }
    }
    Ok(panel)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(2)).build() // never through a proxy
}

/// (address, version) of an editor that's already running, or None.
fn already_open(path: &Path) -> Option<(String, String)> {
    let data = util::read_json(path)?;
    let port = data["port"].as_u64()?;
    let key = data["key"].as_str()?;
    let reply: Json = agent()
        .get(&format!("http://127.0.0.1:{port}/api/ping"))
        .set("X-Editor-Key", key)
        .set("X-From", "mfd")
        .call()
        .ok()?
        .into_string()
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())?;
    if reply["scmfd"] == json!(true) {
        return Some((format!("http://127.0.0.1:{port}/#{key}"), reply["build"].as_str().unwrap_or("").to_string()));
    }
    None
}

/// Close an editor that's from a different version (it keeps its unsaved changes). True if it's closed.
fn replace_older(path: &Path) -> bool {
    let Some(data) = util::read_json(path) else { return false };
    let (Some(port), Some(key)) = (data["port"].as_u64(), data["key"].as_str()) else { return false };
    let sent = agent()
        .post(&format!("http://127.0.0.1:{port}/api/stop"))
        .set("X-Editor-Key", key)
        .set("X-From", "mfd")
        .set("Content-Type", "application/json")
        .send_string("{}");
    if sent.is_err() {
        return false; // it's too old to be asked
    }
    let me = build();
    for _ in 0..40 {
        let found = already_open(path);
        if found.is_none() && !path.exists() {
            return true;
        }
        if let Some((_, b)) = found {
            if b == me {
                return false; // another one has already taken its place
            }
        }
        util::sleep(0.2);
    }
    false
}

fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

pub fn main(args: Args) -> i32 {
    let folder = args.folder.as_ref().map(PathBuf::from).unwrap_or_else(|| util::data().to_path_buf());
    let _ = std::fs::create_dir_all(&folder);
    if let Some(old) = &args.start_from {
        attach_console();
        return match start_from(Path::new(old), &folder) {
            Ok(panel) => {
                let count = |k: &str| {
                    panel[k].as_object().map(|o| o.len()).or_else(|| panel[k].as_array().map(|a| a.len())).unwrap_or(0)
                };
                println!("Done: {} buttons and {} groups.", count("buttons"), count("groups"));
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
    }
    let where_ = folder.join("editor.json");
    let mut found = already_open(&where_);
    if let Some((_, b)) = &found {
        if *b != build() && replace_older(&where_) {
            found = None;
        }
    }
    if let Some((url, _)) = found {
        if args.no_browser {
            attach_console();
            println!("Already open: {url}");
        } else {
            util::open_url(&url);
        }
        return 0;
    }
    // only now, because starting a new log erases the old one
    let log_path = folder.join("editor.log");
    let _ = std::fs::remove_file(&log_path);
    logger::init(&log_path, false, true);
    let listener = match listen(args.port.unwrap_or(0)) {
        Ok(l) => l,
        Err(e) => {
            log::error!("the editor couldn't run: {e}");
            return 1;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let server = match tiny_http::Server::from_listener(listener, None) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            log::error!("the editor couldn't run: {e}");
            return 1;
        }
    };
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(util::random_bytes(24));
    let (cfg, state) = read_settings(&folder);
    let session = Session::new(Store::new(&folder), &cfg, &state);
    let (tx, rx) = mpsc::channel();
    let size = session.preview.area().w;
    let shared = Arc::new(Shared {
        news: Mutex::new(News {
            no: 0,
            frame_no: 0,
            body: Arc::new(Vec::new()),
            status: "{}".into(),
            size,
            show: false,
            mfd_at: -99.0,
            mfd_blocked: String::new(),
            app_state: Json::Null,
            to_app: Vec::new(),
            page_at: util::mono(),
            idle: 0.0,
            watched_at: -99.0,
            stopping: false,
            clock: None,
        }),
        cv: Condvar::new(),
        key: key.clone(),
        hosts: vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")],
        jobs: Mutex::new(tx),
    });
    let mut editor = Editor { shared, jobs: rx, session, server, port };
    if let Err(e) = util::write_json(&where_, &json!({"port": editor.port, "key": key})) {
        log::error!("couldn't write {}: {e}", where_.display());
    }
    log::info!("the editor is ready on port {port}"); // the key is never logged
    let url = format!("http://127.0.0.1:{port}/#{key}");
    if args.no_browser {
        attach_console();
        println!("Open {url}");
    } else {
        util::open_url(&url);
    }
    editor.run();
    let _ = std::fs::remove_file(&where_);
    log::info!("closed");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pages_own_files_are_served() {
        for (url, name, _) in FILES {
            assert!(url.starts_with('/') && !url.contains(".."));
            assert!(WEB.iter().any(|w| w.0 == name && !w.1.is_empty()), "{name} isn't built in");
        }
        for url in ["/../config.json", "/index.html/..", "/editor.js?x", "//editor.js", "/EDITOR.JS"] {
            assert!(!FILES.iter().any(|f| f.0 == url), "{url}");
        }
    }

    #[test]
    fn keys_compare_whole() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
        assert!(!same(b"", b"a"));
    }

    #[test]
    fn query_strings_are_read() {
        let q = query("/api/frame?after=3&have=-1&flag");
        assert_eq!(q.get("after").map(String::as_str), Some("3"));
        assert_eq!(q.get("have").map(String::as_str), Some("-1"));
        assert_eq!(q.get("flag").map(String::as_str), Some(""));
        assert!(query("/api/frame").is_empty());
    }
}
