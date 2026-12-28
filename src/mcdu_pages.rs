//! What the MCDU shows and what its keys do: a few pages of Star Citizen telemetry in an Airbus-like layout (a title,
//! six label/value pairs beside the line select keys, and a scratchpad line), and any key bound to a game keybind.
//!
//! Layout: row 0 is the title, rows 1-12 are six pairs (a small label above a large value; the value row lines up with
//! LSK n), row 13 is the scratchpad.
use crate::core::Core;
use crate::mcdu::{key_name, key_number, Color, Screen, COLS};
use crate::pages::fmt_alt;
use crate::util::Json;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Menu,
    Ship,
    Flight,
    Nav,
    Systems,
    Game,
    Keys,
}

/// (config name, what it shows), for the start page choice.
pub const PAGES: [(&str, &str); 7] = [
    ("menu", "Menu"),
    ("ship", "Ship: gear, doors, lights, fuel"),
    ("flight", "Flight: speed, altitude, G, IFCS"),
    ("nav", "Nav: waypoint, range, time to go"),
    ("systems", "Systems: power and cautions"),
    ("game", "Game: running, telemetry, clock"),
    ("keys", "Keys: names and keybinds"),
];

const ORDER: [Page; 6] = [Page::Ship, Page::Flight, Page::Nav, Page::Systems, Page::Game, Page::Keys];

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Menu => "SC MFD MENU",
            Page::Ship => "SHIP",
            Page::Flight => "FLIGHT",
            Page::Nav => "NAV",
            Page::Systems => "SYSTEMS",
            Page::Game => "GAME",
            Page::Keys => "KEYS",
        }
    }

    fn from_name(s: &str) -> Option<Page> {
        [Page::Menu, Page::Ship, Page::Flight, Page::Nav, Page::Systems, Page::Game, Page::Keys]
            .into_iter()
            .find(|p| p.title().eq_ignore_ascii_case(s) || (s.eq_ignore_ascii_case("menu") && *p == Page::Menu))
    }
}

/// What a key asks the app to do.
#[derive(Debug, PartialEq)]
pub enum Do {
    /// send this key combo to the game
    Send(String),
    /// screen brightness up or down a step
    Brightness(i32),
}

pub struct McduUi {
    pub page: Page,
    /// which screenful of a long page (SYSTEMS, KEYS)
    sub: usize,
    scratch: String,
    /// a message in the scratchpad until this time
    note: Option<(String, Color, f64)>,
    /// key number -> combo, from config.json "mcdu": {"keys": {...}}
    binds: BTreeMap<u16, String>,
    last_key: Option<u16>,
    /// screen, key backlight and indicator brightness, 0-255
    pub screen_level: u8,
    pub key_level: u8,
    pub marker_level: u8,
}

fn level(cfg: &Json, key: &str, default: f64) -> u8 {
    (cfg[key].as_f64().unwrap_or(default).clamp(0.0, 100.0) * 2.55).round() as u8
}

impl McduUi {
    pub fn new(cfg: &Json) -> McduUi {
        let mut binds = BTreeMap::new();
        if let Some(m) = cfg["keys"].as_object() {
            for (k, v) in m {
                match (key_number(k), v.as_str()) {
                    (Some(n), Some(combo)) if !combo.trim().is_empty() => {
                        binds.insert(n, combo.trim().to_string());
                    }
                    (None, _) => log::warn!(
                        "MCDU: config.json names a key it doesn't have: {k:?} (see the KEYS page for the names)"
                    ),
                    _ => {}
                }
            }
        }
        let page = cfg["page"].as_str().and_then(Page::from_name).unwrap_or(Page::Menu);
        McduUi {
            page,
            sub: 0,
            scratch: String::new(),
            note: None,
            binds,
            last_key: None,
            screen_level: level(cfg, "brightness", 90.0),
            key_level: level(cfg, "key_lights", 60.0),
            marker_level: level(cfg, "indicators", 80.0),
        }
    }

    pub fn binds(&self) -> &BTreeMap<u16, String> {
        &self.binds
    }

    pub fn last_key(&self) -> Option<u16> {
        self.last_key
    }

    /// New settings from config.json; the page showing and the last key stay.
    pub fn reload(&mut self, cfg: &Json) {
        let fresh = McduUi::new(cfg);
        self.binds = fresh.binds;
        self.screen_level = fresh.screen_level;
        self.key_level = fresh.key_level;
        self.marker_level = fresh.marker_level;
    }

    fn note(&mut self, c: &Core, text: &str, color: Color) {
        self.note = Some((text.to_string(), color, c.t + 2.5));
    }

    fn go(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.sub = 0;
        }
    }

    /// A key went down or up. `game_in_front` says whether a bound key would reach the game.
    pub fn on_key(&mut self, c: &Core, n: u16, down: bool, game_in_front: bool) -> Vec<Do> {
        if !down {
            return Vec::new();
        }
        let name = key_name(n);
        self.last_key = Some(n);
        log::debug!("MCDU key {name} (button {n})");
        if let Some(combo) = self.binds.get(&n).cloned() {
            if game_in_front {
                self.note(c, &format!("{name}: {}", crate::keys::pretty(&combo)), Color::Green);
                return vec![Do::Send(combo)];
            }
            self.note(c, "STAR CITIZEN NOT IN FRONT", Color::Amber);
            return Vec::new();
        }
        match name {
            "MENU" => self.go(Page::Menu),
            "INIT" => self.go(Page::Ship),
            "PROG" | "PERF" => self.go(Page::Flight),
            "FPLN" | "DIR" | "RADNAV" | "SECFPLN" => self.go(Page::Nav),
            "DATA" | "FUELPRED" => self.go(Page::Systems),
            "ATCCOMM" | "AIRPORT" => self.go(Page::Game),
            "UP" | "DOWN" => {
                let i = ORDER.iter().position(|p| *p == self.page).unwrap_or(0) as i32;
                let step = if name == "DOWN" { 1 } else { -1 };
                self.go(ORDER[(i + step).rem_euclid(ORDER.len() as i32) as usize]);
            }
            "LEFT" => self.sub = self.sub.saturating_sub(1),
            "RIGHT" => self.sub += 1,
            "BRT" | "DIM" => {
                let step: i32 = if name == "BRT" { 26 } else { -26 };
                self.screen_level = (self.screen_level as i32 + step).clamp(26, 255) as u8;
                self.note(c, &format!("BRIGHTNESS {}%", (self.screen_level as f64 / 2.55).round()), Color::White);
                return vec![Do::Brightness(step.signum())];
            }
            "CLR" => {
                if self.note.take().is_none() {
                    self.scratch.pop();
                }
            }
            "SP" => self.type_char(' '),
            "+/-" => self.type_char('-'),
            "OVFY" => self.type_char('Δ'),
            k if k.starts_with("LSK") => self.on_lsk(k),
            k if k.chars().count() == 1 => self.type_char(k.chars().next().unwrap()),
            _ => {}
        }
        Vec::new()
    }

    fn type_char(&mut self, ch: char) {
        self.note = None;
        if self.scratch.chars().count() < COLS {
            self.scratch.push(ch);
        }
    }

    fn on_lsk(&mut self, k: &str) {
        let left = k.ends_with('L');
        let row: usize = k[3..4].parse().unwrap_or(0);
        if self.page == Page::Menu {
            let at = (row - 1) * 2 + if left { 0 } else { 1 };
            if let Some(p) = ORDER.get(at) {
                self.go(*p);
            }
        } else if row == 6 && left {
            self.go(Page::Menu);
        }
    }

    /// The indicators to light: RDY with live telemetry, FAIL on a major caution, FM with a waypoint set, IND while a
    /// quantum jump is on, MENU on the menu page, STATUS while the game is running.
    pub fn indicators(&self, c: &Core) -> Vec<u8> {
        let t = c.tel();
        let mut on = Vec::new();
        if t.live {
            on.push(14);
            if t.annun.values().any(|v| v.starts_with("MAJOR")) {
                on.push(8);
            }
            if t.wp_name.is_some() {
                on.push(9);
            }
            if t.quantum {
                on.push(13);
            }
        }
        if self.page == Page::Menu {
            on.push(11);
        }
        if c.power.game == Some(true) {
            on.push(15);
        }
        on
    }

    pub fn screen(&mut self, c: &Core) -> Screen {
        let mut s = Screen::default();
        let pages = self.page_count(c);
        if self.sub >= pages {
            self.sub = pages - 1;
        }
        s.center(0, self.page.title(), Color::White, false);
        if pages > 1 {
            s.right(0, &format!("{}/{}", self.sub + 1, pages), Color::White, true);
        }
        match self.page {
            Page::Menu => self.menu(c, &mut s),
            Page::Ship => ship(c, &mut s),
            Page::Flight => flight(c, &mut s),
            Page::Nav => nav(c, &mut s),
            Page::Systems => self.systems(c, &mut s),
            Page::Game => game(c, &mut s),
            Page::Keys => self.keys(&mut s),
        }
        if self.page != Page::Menu {
            s.left(12, "<MENU", Color::White, false);
        }
        match &self.note {
            Some((text, color, until)) if c.t < *until => s.left(13, text, *color, false),
            _ => {
                if !self.scratch.is_empty() {
                    s.left(13, &self.scratch, Color::White, false);
                } else if !c.tel().live {
                    s.left(13, "NO TELEMETRY", Color::Amber, true);
                }
            }
        }
        s
    }

    fn page_count(&self, c: &Core) -> usize {
        match self.page {
            Page::Systems => systems_items(c).len().div_ceil(10).max(1),
            Page::Keys => self.binds.len().div_ceil(10).max(1),
            _ => 1,
        }
    }

    fn menu(&self, c: &Core, s: &mut Screen) {
        for (i, p) in ORDER.iter().enumerate() {
            let row = 2 + (i / 2) * 2;
            if i % 2 == 0 {
                s.left(row, &format!("<{}", p.title()), Color::Cyan, false);
            } else {
                s.right(row, &format!("{}>", p.title()), Color::Cyan, false);
            }
        }
        let t = c.tel();
        s.left(9, "TELEMETRY", Color::White, true);
        s.left(10, t.source, if t.live { Color::Green } else { Color::Amber }, false);
        s.right(9, "LINK", Color::White, true);
        s.right(10, if t.live { "LIVE" } else { "---" }, if t.live { Color::Green } else { Color::Amber }, false);
        s.left(11, "MCDU KEYS BOUND", Color::White, true);
        s.left(12, &self.binds.len().to_string(), Color::Cyan, false);
    }

    fn systems(&self, c: &Core, s: &mut Screen) {
        let items = systems_items(c);
        if items.is_empty() {
            s.center(6, "NO SYSTEMS DATA", Color::Amber, false);
            return;
        }
        for (i, (name, value, color)) in items.iter().skip(self.sub * 10).take(10).enumerate() {
            let row = 2 + (i / 2) * 2;
            if i % 2 == 0 {
                s.left(row - 1, name, Color::White, true);
                s.left(row, value, *color, false);
            } else {
                s.right(row - 1, name, Color::White, true);
                s.right(row, value, *color, false);
            }
        }
    }

    fn keys(&self, s: &mut Screen) {
        s.left(1, "LAST KEY", Color::White, true);
        s.left(2, self.last_key.map(key_name).unwrap_or("PRESS ONE"), Color::Cyan, false);
        if self.binds.is_empty() {
            s.left(4, "NONE BOUND YET: ADD", Color::White, true);
            s.left(5, "config.json \"mcdu\":", Color::White, true);
            s.left(6, "{\"keys\": {\"N\": \"n\"}}", Color::Green, true);
            s.left(8, "N SENDS N (LANDING GEAR)", Color::White, true);
            return;
        }
        for (i, (k, combo)) in self.binds.iter().skip(self.sub * 10).take(10).enumerate() {
            let row = 3 + i;
            let text = format!("{:<9}{}", key_name(*k), crate::keys::pretty(combo));
            s.left(row, &text, Color::Green, true);
        }
    }
}

fn pct(v: Option<f64>) -> String {
    match v {
        Some(f) if f.is_finite() => format!("{:.0}%", (f * 100.0).clamp(0.0, 999.0)),
        _ => "---".into(),
    }
}

fn pct_color(v: Option<f64>) -> Color {
    match v {
        Some(f) if f <= 0.1 => Color::Red,
        Some(f) if f <= 0.25 => Color::Amber,
        Some(_) => Color::Green,
        None => Color::Grey,
    }
}

fn yes_no(v: Option<bool>, yes: &str, no: &str) -> (String, Color) {
    match v {
        Some(true) => (yes.to_string(), Color::Green),
        Some(false) => (no.to_string(), Color::White),
        None => ("---".to_string(), Color::Grey),
    }
}

/// A label/value pair beside LSK `n` (1-6), on the left or the right.
fn pair(s: &mut Screen, n: usize, left: bool, label: &str, value: &str, color: Color) {
    let (lr, vr) = (n * 2 - 1, n * 2);
    if left {
        s.left(lr, label, Color::White, true);
        s.left(vr, value, color, false);
    } else {
        s.right(lr, label, Color::White, true);
        s.right(vr, value, color, false);
    }
}

fn ship(c: &Core, s: &mut Screen) {
    let t = c.tel();
    let name = t.ship.clone().unwrap_or_else(|| "NO SHIP".into());
    pair(s, 1, true, "SHIP", &name, if t.ship.is_some() { Color::Cyan } else { Color::Grey });
    let role = t.crew_role.clone().or_else(|| t.locomotion.clone()).unwrap_or_else(|| "---".into()).replace('_', " ");
    pair(s, 2, true, "ROLE", &role, Color::Green);
    if let Some(seats) = t.eject_seats {
        pair(s, 2, false, "EJECT SEATS", &seats.to_string(), Color::Green);
    }
    pair(s, 3, true, "GEAR", t.gear.as_deref().unwrap_or("---"), Color::Green);
    let doors = match (t.doors_open, t.doors_locked) {
        (Some(true), _) => ("OPEN".to_string(), Color::Amber),
        (_, Some(true)) => ("LOCKED".to_string(), Color::Green),
        (Some(false), _) => ("CLOSED".to_string(), Color::Green),
        _ => ("---".to_string(), Color::Grey),
    };
    pair(s, 3, false, "DOORS", &doors.0, doors.1);
    let (l, lc) = yes_no(t.lights, "ON", "OFF");
    pair(s, 4, true, "LIGHTS", &l, lc);
    pair(s, 4, false, "VTOL", t.vtol.as_deref().unwrap_or("---"), Color::Green);
    pair(s, 5, true, "HYDROGEN", &pct(t.h2), pct_color(t.h2));
    pair(s, 5, false, "QUANTUM", &pct(t.qt), pct_color(t.qt));
    if let Some(h) = t.health {
        s.right(11, "HEALTH", Color::White, true);
        s.right(12, &pct(Some(h)), pct_color(Some(h)), false);
    }
    if t.hull.is_some() || t.shield.is_some() {
        pair(s, 1, false, "HULL", &pct(t.hull), pct_color(t.hull));
        s.left(11, "SHIELDS", Color::White, true);
        s.left(12, &pct(t.shield), pct_color(t.shield), false);
    }
}

fn flight(c: &Core, s: &mut Screen) {
    let t = c.tel();
    pair(s, 1, true, "SPEED M/S", &t.speed.map(|v| format!("{v:.0}")).unwrap_or("---".into()), Color::Green);
    let boost = match t.boost {
        Some((on, level)) => (
            format!("{}{}", if on { "ON " } else { "" }, level.map(|l| pct(Some(l))).unwrap_or_default())
                .trim()
                .to_string(),
            if on { Color::Amber } else { Color::Green },
        ),
        None => ("---".to_string(), Color::Grey),
    };
    pair(s, 1, false, "BOOST", if boost.0.is_empty() { "OFF" } else { &boost.0 }, boost.1);
    pair(s, 2, true, "ALT", &fmt_alt(t.altitude), Color::Green);
    pair(s, 2, false, "RADAR ALT", &fmt_alt(t.radar_alt), Color::Green);
    pair(s, 3, true, "VSI", &t.vsi.map(|v| format!("{v:+.0}")).unwrap_or("---".into()), Color::Green);
    pair(
        s,
        3,
        false,
        "HDG",
        &t.heading.map(|h| format!("{:03.0}°", h.rem_euclid(360.0))).unwrap_or("---".into()),
        Color::Green,
    );
    let g = t.g.map(|g| format!("{:.1}", g.0)).unwrap_or("---".into());
    pair(s, 4, true, "G", &g, if t.g.map(|g| g.0.abs() > 6.0).unwrap_or(false) { Color::Amber } else { Color::Green });
    let (l, lc) = yes_no(t.landed, "LANDED", "FLYING");
    pair(s, 4, false, "STATE", &l, lc);
    let modes: Vec<&str> = t.ifcs.iter().filter(|(_, on)| **on).map(|(k, _)| k.as_str()).collect();
    pair(s, 5, true, "IFCS", &if modes.is_empty() { "---".into() } else { modes.join(" ") }, Color::Cyan);
    let qt = if t.quantum {
        ("ENGAGED", Color::Magenta)
    } else if t.taken_over {
        ("AUTO", Color::Amber)
    } else {
        ("OFF", Color::White)
    };
    pair(s, 5, false, "QUANTUM", qt.0, qt.1);
}

fn nav(c: &Core, s: &mut Screen) {
    let t = c.tel();
    match &t.wp_name {
        Some(name) => {
            s.left(1, "WAYPOINT", Color::White, true);
            s.left(2, name, Color::Magenta, false);
            if name.chars().count() > COLS {
                s.left(3, &name.chars().skip(COLS).collect::<String>(), Color::Magenta, false);
            }
        }
        None => pair(s, 1, true, "WAYPOINT", "NONE SET", Color::Grey),
    }
    pair(
        s,
        2,
        true,
        "BRG",
        &t.wp_bearing.map(|b| format!("{:03.0}°", b.rem_euclid(360.0))).unwrap_or("---".into()),
        Color::Green,
    );
    pair(
        s,
        2,
        false,
        "RANGE",
        &t.wp_range.map(|r| crate::widgets::distance(r * 1000.0)).unwrap_or("---".into()),
        Color::Green,
    );
    let eta = t.jump.as_ref().and_then(|j| j.eta);
    let straight = t.wp_range.zip(t.speed).filter(|(_, v)| *v > 1.0).map(|(r, v)| r * 1000.0 / v);
    let ttg = match eta.or(straight) {
        Some(secs) => {
            let secs = secs as i64;
            if secs >= 3600 {
                format!("{}H{:02}", secs / 3600, secs % 3600 / 60)
            } else {
                format!("{:02}:{:02}", secs / 60, secs % 60)
            }
        }
        _ => "---".into(),
    };
    pair(s, 3, true, "TIME TO GO", &ttg, Color::Green);
    pair(s, 3, false, "GS M/S", &t.speed.map(|v| format!("{v:.0}")).unwrap_or("---".into()), Color::Green);
    pair(
        s,
        4,
        true,
        "HDG",
        &t.heading.map(|h| format!("{:03.0}°", h.rem_euclid(360.0))).unwrap_or("---".into()),
        Color::Green,
    );
    pair(s, 4, false, "ALT", &fmt_alt(t.altitude), Color::Green);
    if let Some(place) = t.place.last() {
        s.left(11, "WHERE YOU ARE", Color::White, true);
        s.left(12, &place.chars().take(COLS).collect::<String>(), Color::Cyan, false);
    }
    if let Some(temp) = t.ext_temp {
        pair(s, 5, true, "OUTSIDE", &format!("{temp:.0}°C"), Color::Green);
    }
    if let Some(b) = t.breathable {
        let (v, col) = if b { ("BREATHABLE", Color::Green) } else { ("NO AIR", Color::Amber) };
        pair(s, 5, false, "ATMOSPHERE", v, col);
    }
}

/// (name, value, colour) for every power switch and caution light the game reports.
fn systems_items(c: &Core) -> Vec<(String, String, Color)> {
    let t = c.tel();
    let mut out = Vec::new();
    for (k, on) in &t.power {
        out.push((
            k.clone(),
            if *on { "ON".into() } else { "OFF".into() },
            if *on { Color::Green } else { Color::White },
        ));
    }
    for (k, v) in &t.annun {
        let (text, color) = match v.as_str() {
            "NOMINAL" => ("OK", Color::Green),
            v if v.starts_with("MAJOR") => ("WARNING", Color::Red),
            v if v.starts_with("MINOR") => ("CAUTION", Color::Amber),
            _ => ("---", Color::Grey),
        };
        out.push((k.clone(), text.into(), color));
    }
    out
}

fn game(c: &Core, s: &mut Screen) {
    let (g, gc) = match c.power.game {
        Some(true) => ("RUNNING", Color::Green),
        Some(false) => ("NOT RUNNING", Color::Amber),
        None => ("---", Color::Grey),
    };
    pair(s, 1, true, "STAR CITIZEN", g, gc);
    let t = c.tel();
    pair(s, 2, true, "TELEMETRY", t.source, if t.live { Color::Green } else { Color::Amber });
    pair(s, 2, false, "LINK", if t.live { "LIVE" } else { "---" }, if t.live { Color::Green } else { Color::Amber });
    let target = c.cfg["sc_keys"]["send_to"].as_str().unwrap_or("");
    let front = target.is_empty() || c.foreground_exe() == target.to_lowercase();
    pair(s, 3, true, "KEYS GO TO", if target.is_empty() { "ANY WINDOW" } else { target }, Color::Cyan);
    pair(
        s,
        4,
        true,
        "GAME WINDOW",
        if front { "IN FRONT" } else { "BEHIND" },
        if front { Color::Green } else { Color::Amber },
    );
    pair(s, 4, false, "MFDS", &c.stations.to_string(), Color::Green);
    let (h, m, _) = crate::util::local_hms(crate::util::now());
    pair(s, 5, false, "LOCAL TIME", &format!("{h:02}:{m:02}"), Color::Green);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_names() {
        assert_eq!(Page::from_name("flight"), Some(Page::Flight));
        assert_eq!(Page::from_name("MENU"), Some(Page::Menu));
        assert_eq!(Page::from_name("nope"), None);
    }

    #[test]
    fn pairs_sit_beside_their_keys() {
        let mut s = Screen::default();
        pair(&mut s, 3, false, "DOORS", "OPEN", Color::Amber);
        let text = s.text();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[5].ends_with("DOORS"));
        assert!(lines[6].ends_with("OPEN"));
    }

    #[test]
    fn binds_come_from_the_config() {
        let cfg: Json = serde_json::json!({"keys": {"N": "n", "LSK 1R": "lalt+n", "BOGUS": "x"}, "page": "nav"});
        let ui = McduUi::new(&cfg);
        assert_eq!(ui.binds.get(&58).map(|s| s.as_str()), Some("n"));
        assert_eq!(ui.binds.get(&7).map(|s| s.as_str()), Some("lalt+n"));
        assert_eq!(ui.binds.len(), 2);
        assert_eq!(ui.page, Page::Nav);
    }
}
