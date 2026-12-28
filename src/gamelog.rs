//! Read Star Citizen's Game.log for status: server, last location, armistice / monitored-space / jurisdiction, and a
//! feed of notable events. It only ever reads a text file, opened and closed on every poll.
use crate::procs;
use crate::util;
use regex_lite::Regex;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, OnceLock};

pub const POLL_S: f64 = 0.5;
pub const LOCATE_S: f64 = 5.0;
const MAX_READ: u64 = 64 * 1024 * 1024;

pub const MAKERS: [(&str, &str); 19] = [
    ("AEGS", "AEGIS"),
    ("ANVL", "ANVIL"),
    ("ARGO", "ARGO"),
    ("BANU", "BANU"),
    ("CNOU", "C.O."),
    ("CRUS", "CRUSADER"),
    ("DRAK", "DRAKE"),
    ("ESPR", "ESPERIA"),
    ("GAMA", "GATAC"),
    ("GRIN", "GREYCAT"),
    ("KRIG", "KRUGER"),
    ("MISC", "MISC"),
    ("MRAI", "MIRAI"),
    ("ORIG", "ORIGIN"),
    ("RSI", "RSI"),
    ("TMBL", "TUMBRIL"),
    ("VNCL", "VANDUUL"),
    ("XIAN", "AOPOA"),
    ("XNAA", "AOPOA"),
];
pub fn maker(code: &str) -> Option<&'static str> {
    MAKERS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}
const PLANETS: [(&str, &str); 10] = [
    ("Stanton1", "HURSTON"),
    ("Stanton2", "CRUSADER"),
    ("Stanton3", "ARCCORP"),
    ("Stanton4", "MICROTECH"),
    ("Pyro1", "PYRO I"),
    ("Pyro2", "MONOX"),
    ("Pyro3", "BLOOM"),
    ("Pyro4", "PYRO IV"),
    ("Pyro5", "PYRO V"),
    ("Pyro6", "TERMINUS"),
];
fn planet(code: &str) -> Option<&'static str> {
    PLANETS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}
const LOCAL: [(&str, &str); 7] = [
    ("CRUSADER INDUSTRIES", "STANTON"),
    ("ARCCORP", "STANTON"),
    ("HURSTON DYNAMICS", "STANTON"),
    ("MICROTECH", "STANTON"),
    ("KLESCHER REHABILITATION", "STANTON"),
    ("ROUGH & READY", "PYRO"),
    ("PEOPLE'S ALLIANCE", "NYX"),
];
const REGIONS: [(&str, &str); 8] = [
    ("use", "US EAST"),
    ("usw", "US WEST"),
    ("euw", "EU WEST"),
    ("euc", "EU CENTRAL"),
    ("eun", "EU NORTH"),
    ("apse", "AUSTRALIA"),
    ("apne", "ASIA"),
    ("aps", "ASIA"),
];
pub const MENU_LINE: &str = "Loading screen for Frontend_Main";

struct Res {
    time: Regex,
    shard: Regex,
    chr: Regex,
    player_loc: Regex,
    note: Regex,
    death: Regex,
    skip: Regex,
    jp: Regex,
    rest: Regex,
}

fn re() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        time: Regex::new(r"^<(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?)Z>").unwrap(),
        shard: Regex::new(r"<Join PU>.*?shard\[([^\]]+)\]").unwrap(),
        chr: Regex::new(r"<AccountLoginCharacterStatus_Character>.*?\bname (\S+) - state STATE_CURRENT").unwrap(),
        player_loc: Regex::new(r"<RequestLocationInventory> Player\[([^\]]+)\] requested inventory for Location\[([^\]]+)\]").unwrap(),
        note: Regex::new(r#"Added notification "([^"]*)""#).unwrap(),
        death: Regex::new(r"<Actor Death> CActor::Kill: '([^']+)' \[\d+\] in zone '([^']*)' killed by '([^']+)' \[\d+\](?: using '([^']*)')?.*?damage type '([^']*)'").unwrap(),
        skip: Regex::new(r"(?i)^(Quantum Travel Calibration|Dock With|Submit |Undock From|You have joined|Entered Monitored|Exited Monitored|Entering Armistice|Leaving Armistice|Entered .* Jurisdiction|Left .* Jurisdiction)").unwrap(),
        jp: Regex::new(r"^RR_JP_([A-Z][a-z]+)([A-Z][a-z]+)$").unwrap(),
        rest: Regex::new(r"^RR_P(\d)_L(\d)$").unwrap(),
    })
}

fn strip_trailing_number(raw: &str) -> &str {
    if let Some(i) = raw.rfind('_') {
        let tail = &raw[i + 1..];
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            return &raw[..i];
        }
    }
    raw
}

/// 'RSI_Meteor_Collector_Military_123456' -> 'RSI METEOR COLLECTOR MILITARY'
pub fn pretty_ship(raw: &str) -> String {
    let mut parts: Vec<String> = strip_trailing_number(raw).split('_').map(String::from).collect();
    if let Some(m) = parts.first().and_then(|p| maker(p)) {
        parts[0] = m.to_string();
    }
    parts.join(" ").to_uppercase()
}

fn split_camel(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_ascii_lowercase();
        out.push(c);
    }
    out
}

/// 'Stanton3_Area18' -> 'AREA18 · ARCCORP', 'RR_JP_StantonPyro' -> 'PYRO GATEWAY'
pub fn pretty_location(raw: &str) -> String {
    let r = re();
    if let Some(m) = r.jp.captures(raw) {
        return format!("{} GATEWAY", m[2].to_uppercase());
    }
    if let Some(m) = r.rest.captures(raw) {
        let p = planet(&format!("Pyro{}", &m[1])).map(String::from).unwrap_or_else(|| format!("PYRO {}", &m[1]));
        return format!("{p} L{} REST STOP", &m[2]);
    }
    let parts: Vec<&str> = raw.split('_').collect();
    if let (Some(pl), true) = (planet(parts[0]), parts.len() > 1) {
        let mut words: Vec<&str> = parts[1..]
            .iter()
            .copied()
            .filter(|p| p.chars().next().map(|c| c.is_uppercase()).unwrap_or(false))
            .collect();
        if words.is_empty() {
            words = parts[1..2].to_vec();
        }
        let place = split_camel(&words.join(" ")).to_uppercase();
        return format!("{place} \u{b7} {pl}");
    }
    parts.join(" ").to_uppercase()
}

/// 'RR_JP_PyroStanton' -> 'PYRO', or None if the name doesn't say.
pub fn system_of(raw: &str) -> Option<String> {
    for (i, _) in raw.match_indices(['S', 'P', 'N']) {
        if i == 0 || raw.as_bytes()[i - 1] == b'_' {
            for sys in ["Stanton", "Pyro", "Nyx"] {
                if raw[i..].starts_with(sys) {
                    return Some(sys.to_uppercase());
                }
            }
        }
    }
    let b = raw.as_bytes();
    if raw.starts_with("RR_P") && b.len() > 5 && b[4].is_ascii_digit() && b[5] == b'_' {
        return Some("PYRO".into());
    }
    for code in ["CRU", "HUR", "ARC", "MIC"] {
        if raw.starts_with(&format!("RR_{code}_")) {
            return Some("STANTON".into());
        }
    }
    if raw == "GrimHEX" {
        return Some("STANTON".into());
    }
    None
}

/// 'pub_use1b_123_080' -> 'US EAST'
pub fn region_of(shard: &str) -> String {
    let code = shard.split('_').nth(1).unwrap_or("").to_lowercase();
    for (prefix, name) in REGIONS {
        if code.starts_with(prefix) {
            return name.into();
        }
    }
    if code.is_empty() {
        "?".into()
    } else {
        code.to_uppercase()
    }
}

fn npc(name: &str) -> String {
    let six_digits = name.split('_').skip(1).any(|p| p.len() >= 6 && p.chars().take(6).all(|c| c.is_ascii_digit()));
    if name.contains("NPC") || name.contains("PU_") || six_digits {
        "NPC".into()
    } else {
        name.to_uppercase()
    }
}

#[derive(Clone, Debug, Default)]
pub struct GameLogState {
    pub player: Option<String>,
    pub shard: Option<String>,
    pub region: Option<String>,
    pub joined_at: Option<f64>,
    pub location: Option<String>,
    pub armistice: Option<bool>,
    pub monitored: Option<bool>,
    pub jurisdiction: Option<String>,
    pub reported: Option<String>,
    pub system: Option<String>,
    pub travelled: bool,
    pub at_gateway: bool,
    pub border: bool,
    pub quit: bool,
    pub started_at: Option<f64>,
    pub menu_at: Option<f64>,
    pub events: VecDeque<(f64, String, &'static str)>,
    pub refuelled_at: Option<f64>,
}

impl GameLogState {
    pub fn joined(&mut self) {
        self.armistice = None;
        self.monitored = None;
        self.jurisdiction = None;
        self.reported = None;
        self.system = None;
        self.travelled = false;
        self.at_gateway = false;
        self.border = false;
    }

    fn in_system(&mut self, system: Option<String>) {
        if let Some(s) = system {
            if Some(&s) != self.system.as_ref() {
                self.travelled = self.travelled || self.system.is_some();
                self.system = Some(s);
            }
        }
    }

    fn at_place(&mut self, raw: &str) {
        self.in_system(system_of(raw));
        self.at_gateway = raw.starts_with("RR_JP_");
        if !self.at_gateway {
            self.border = false;
        }
        self.update_jurisdiction();
    }

    fn left_monitored(&mut self) {
        self.at_gateway = false;
        self.border = false;
        self.update_jurisdiction();
    }

    fn entered_jurisdiction(&mut self, name: String) {
        if name == "UEE" {
            self.border = self.reported.as_deref() == Some("UNGOVERNED")
                || (self.reported.as_deref() == Some("UEE") && self.border);
        } else {
            self.at_gateway = false;
            self.border = false;
            self.in_system(LOCAL.iter().find(|(n, _)| *n == name).map(|(_, s)| s.to_string()));
        }
        self.reported = Some(name);
        self.update_jurisdiction();
    }

    pub fn update_jurisdiction(&mut self) {
        let mut name = self.reported.clone();
        let sys = self.system.as_deref();
        if name.as_deref() == Some("UEE")
            && matches!(sys, Some("PYRO") | Some("NYX"))
            && !(self.at_gateway || self.border)
        {
            name = Some("UNGOVERNED".into());
        } else if name.as_deref() == Some("UNGOVERNED") && sys == Some("STANTON") && self.travelled {
            name = Some("UEE".into());
        }
        self.jurisdiction = name;
    }

    fn push_event(&mut self, e: (f64, String, &'static str)) {
        if self.events.len() == 12 {
            self.events.pop_front();
        }
        self.events.push_back(e);
    }
}

fn epoch(stamp: &str) -> f64 {
    util::parse_iso(&format!("{stamp}Z")).unwrap_or_else(util::now)
}

struct Inner {
    configured: String,
    path: Option<String>,
    pos: u64,
    ctime: Option<std::time::SystemTime>,
    partial: Vec<u8>,
    next_locate: f64,
    wanted: Option<String>,
}

pub struct GameLog {
    pub running: Mutex<bool>,
    state: Mutex<GameLogState>,
    inner: Mutex<Inner>,
    pub error: Mutex<Option<String>>,
}

impl GameLog {
    pub fn new(path: &str) -> Arc<Self> {
        Arc::new(GameLog {
            running: Mutex::new(false),
            state: Mutex::new(GameLogState::default()),
            inner: Mutex::new(Inner {
                configured: path.to_string(),
                path: None,
                pos: 0,
                ctime: None,
                partial: Vec::new(),
                next_locate: 0.0,
                wanted: None,
            }),
            error: Mutex::new(None),
        })
    }

    /// Read this file from now on ("" = find it by itself).
    pub fn use_path(&self, path: &str) {
        self.inner.lock().unwrap().wanted = Some(path.to_string());
    }

    pub fn path(&self) -> Option<String> {
        self.inner.lock().unwrap().path.clone()
    }

    pub fn is_running(&self) -> bool {
        *self.running.lock().unwrap()
    }

    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("gamelog".into())
            .spawn(move || loop {
                if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.poll())) {
                    let msg = e.downcast_ref::<String>().cloned().unwrap_or_else(|| "panic".into());
                    log::error!("Game.log reader: {msg}");
                    *me.error.lock().unwrap() = Some(msg);
                }
                util::sleep(POLL_S);
            })
            .ok();
    }

    pub fn refuelled_at(&self) -> Option<f64> {
        self.state.lock().unwrap().refuelled_at
    }

    pub fn state(&self) -> GameLogState {
        self.state.lock().unwrap().clone()
    }

    fn reset(&self, inner: &mut Inner) {
        inner.pos = 0;
        inner.partial.clear();
        inner.ctime = None;
        *self.state.lock().unwrap() = GameLogState::default();
    }

    pub fn poll(&self) {
        let now = util::now();
        let mut inner = self.inner.lock().unwrap();
        if let Some(wanted) = inner.wanted.take() {
            inner.configured = wanted.clone();
            inner.next_locate = 0.0;
            if wanted.is_empty() {
                inner.path = None;
            }
        }
        if now >= inner.next_locate {
            inner.next_locate = now + LOCATE_S;
            let exe = procs::running_sc_exe();
            *self.running.lock().unwrap() = exe.is_some() || procs::sc_running() == Some(true);
            let mut path = if !inner.configured.is_empty() {
                Some(inner.configured.clone())
            } else {
                exe.as_ref().and_then(|e| {
                    std::path::Path::new(e)
                        .parent()
                        .and_then(|p| p.parent())
                        .map(|p| p.join("Game.log").to_string_lossy().into_owned())
                })
            };
            if path.is_none() && inner.path.is_none() {
                path = find_installed_log();
            }
            if let Some(p) = path {
                if Some(&p) != inner.path.as_ref() && std::path::Path::new(&p).exists() {
                    log::info!("reading {p}");
                    inner.path = Some(p);
                    self.reset(&mut inner);
                }
            }
        }
        let Some(path) = inner.path.clone() else { return };
        let Ok(meta) = std::fs::metadata(&path) else { return };
        let ctime = meta.created().ok();
        if meta.len() < inner.pos || (inner.ctime.is_some() && ctime != inner.ctime) {
            log::info!("Game.log was replaced (game restarted) - starting over");
            self.reset(&mut inner);
        }
        inner.ctime = ctime;
        if meta.len() == inner.pos {
            return;
        }
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        if f.seek(SeekFrom::Start(inner.pos)).is_err() {
            return;
        }
        let mut data = Vec::new();
        let _ = (&mut f).take((meta.len() - inner.pos).min(MAX_READ)).read_to_end(&mut data);
        drop(f);
        inner.pos += data.len() as u64;
        let mut all = std::mem::take(&mut inner.partial);
        all.extend_from_slice(&data);
        let mut lines: Vec<&[u8]> = all.split(|&b| b == b'\n').collect();
        let last = lines.pop().unwrap_or(&[]).to_vec();
        let mut st = self.state.lock().unwrap();
        for raw in lines {
            let line = String::from_utf8_lossy(raw);
            feed(&mut st, line.trim_end_matches('\r'));
        }
        drop(st);
        inner.partial = last;
    }
}

/// Parse one log line into the state.
pub fn feed(s: &mut GameLogState, line: &str) {
    if !line.contains('<') {
        return;
    }
    let r = re();
    let m = r.time.captures(line);
    let when = m.as_ref().map(|m| epoch(&m[1])).unwrap_or_else(util::now);
    if m.is_some() && s.started_at.is_none() {
        s.started_at = Some(when);
    }
    if line.contains(MENU_LINE) && line.contains(" closed") {
        s.menu_at = s.menu_at.or(Some(when));
        return;
    }
    if line.contains("Added notification") {
        if let Some(m) = r.note.captures(line) {
            let t = m[1].split(':').next().unwrap_or("").trim().to_string();
            note(s, when, &t);
        }
        return;
    }
    if let Some(m) = r.shard.captures(line) {
        let shard = m[1].to_string();
        let region = region_of(&shard);
        s.shard = Some(shard);
        s.region = Some(region.clone());
        s.joined_at = Some(when);
        s.joined();
        s.quit = false;
        s.push_event((when, format!("JOINED {region} SERVER"), "fg"));
        return;
    }
    if let Some(m) = r.player_loc.captures(line) {
        if s.player.is_none() {
            s.player = Some(m[1].to_string());
        }
        s.location = Some(pretty_location(&m[2]));
        s.at_place(&m[2]);
        return;
    }
    if let Some(m) = r.chr.captures(line) {
        s.player = Some(m[1].to_string());
        return;
    }
    if let Some(m) = r.death.captures(line) {
        let (victim, killer) = (m[1].to_string(), m[3].to_string());
        if s.player.as_deref() == Some(victim.as_str()) {
            let who = if killer == victim { "SELF".to_string() } else { npc(&killer) };
            s.push_event((when, format!("YOU DIED - {who}"), "alert"));
        } else if s.player.as_deref() == Some(killer.as_str()) {
            s.push_event((when, format!("KILL - {}", npc(&victim)), "warn"));
        }
        return;
    }
    if line.contains("<SystemQuit>") {
        s.quit = true;
        s.push_event((when, "GAME CLOSED".into(), "dim"));
    }
}

fn note(s: &mut GameLogState, when: f64, text: &str) {
    let t = text.to_lowercase();
    if t == "refuel request complete" {
        s.refuelled_at = Some(when);
    }
    if t.starts_with("entering armistice") {
        s.armistice = Some(true);
    } else if t.starts_with("leaving armistice") {
        s.armistice = Some(false);
    } else if t.starts_with("entered monitored") {
        s.monitored = Some(true);
    } else if t.starts_with("exited monitored") {
        s.monitored = Some(false);
        s.left_monitored();
    } else if t.starts_with("entered")
        && t.ends_with("jurisdiction")
        && text.len() >= "entered".len() + "jurisdiction".len()
    {
        let mid = &text["entered".len()..text.len() - "jurisdiction".len()];
        s.entered_jurisdiction(mid.trim().to_uppercase());
    }
    if !text.is_empty() && !re().skip.is_match(text) {
        let short = text.to_uppercase().replace("REQUEST COMPLETED", "READY").replace("REQUEST ", "");
        s.push_event((when, short, "fg"));
    }
}

/// The folders Star Citizen is usually installed in, one for each channel that's there (LIVE, PTU, ...).
pub fn installs() -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for drive in "CDEFGHIJ".chars() {
        for sub in [
            r"Program Files\Roberts Space Industries\StarCitizen",
            r"Roberts Space Industries\StarCitizen",
            "StarCitizen",
            r"Games\StarCitizen",
        ] {
            if let Ok(channels) = std::fs::read_dir(format!("{drive}:\\{sub}")) {
                found.extend(channels.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
    }
    found
}

/// Game.log in the usual install folders (newest if several), or None.
pub fn find_installed_log() -> Option<String> {
    installs()
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("LIVE")))
        .map(|p| p.join("Game.log"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().unwrap_or(std::time::UNIX_EPOCH), p)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(pretty_ship("RSI_Meteor_Collector_Military_123456"), "RSI METEOR COLLECTOR MILITARY");
        assert_eq!(pretty_location("Stanton3_Area18"), "AREA18 \u{b7} ARCCORP");
        assert_eq!(pretty_location("Stanton4_NewBabbage"), "NEW BABBAGE \u{b7} MICROTECH");
        assert_eq!(pretty_location("RR_JP_StantonPyro"), "PYRO GATEWAY");
        assert_eq!(system_of("RR_JP_PyroStanton").as_deref(), Some("PYRO"));
        assert_eq!(region_of("pub_use1b_123_080"), "US EAST");
    }
    #[test]
    fn lines() {
        let mut s = GameLogState::default();
        feed(&mut s, "<2026-11-30T12:00:00.000Z> [Notice] <Join PU> address[1] shard[pub_euw1b_123] port");
        assert_eq!(s.region.as_deref(), Some("EU WEST"));
        feed(&mut s, r#"<2026-11-30T12:00:01.000Z> Added notification "Entered UEE Jurisdiction: " "#);
        assert_eq!(s.jurisdiction.as_deref(), Some("UEE"));
    }
}
