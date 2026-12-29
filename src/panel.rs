//! Panels: their buttons, widgets, groups, colors and style, as plain data that can be saved in a file.
//!
//! A panel never contains code, and only known settings are kept. What a button *does* is part of the app, so editing
//! a panel can't remove it.
use crate::canvas::Rgb;
use crate::util::{self, Json, Obj};
use crate::{config, keys, layout, situation, styles};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const FORMAT: i64 = 1;
pub const POSITIONS: [&str; 3] = ["1", "2", "3"];
pub const FIRST: &str = "ship";
pub const MAX_PANELS: usize = 30;
pub const MAX_ON_POSITION: usize = 10;
pub const MAX_PANEL_NAME: usize = 12;
pub const MAX_SHIP_RULES: usize = 8;
pub const KEEP_OLDER: usize = 20;
pub const MAX_LINES: usize = 3;
pub const MAX_LINE: usize = 12;
pub const MAX_NAME: usize = 30;
pub const MAX_CHOICES: usize = 6;
pub const MAX_SETS: usize = 40;
pub const MAX_SET_NAME: usize = 24;
pub const MENU_OSB: u32 = 18;

pub const PRESETS_JSON: &str = include_str!("../assets/presets.json");
pub const EXAMPLE_JSON: &str = include_str!("../assets/example_panel.json");

/// Ready-made panels: (id, name, what it's for, the file). The first three are views, one per MFD; MIXED is the example
/// panel, made of widgets.
pub const READY_MADE: [(&str, &str, &str, &str); 4] = [
    (
        "fly",
        "FLY",
        "Its pages follow the flight: landing height, speed and heading, the jump; your place and contract on foot",
        include_str!("../assets/panels/fly.json"),
    ),
    (
        "ship",
        "SHIP",
        "Shields, hull, fuel and every system, with the power buttons; the start-up list; your body on foot",
        include_str!("../assets/panels/ship.json"),
    ),
    (
        "fight",
        "FIGHT",
        "Guns, shields, decoys and turrets; the exec hangar timer while there's no fight",
        include_str!("../assets/panels/fight.json"),
    ),
    (
        "mixed",
        "MIXED",
        "Widgets, a bit of everything: power, landing, lights, cautions and the exec hangar",
        EXAMPLE_JSON,
    ),
];

/// What an MFD is for, which picks the panels it starts with: (focus, the ready-made panels on switch positions 1, 2
/// and 3). Every MFD has all three, its own first.
pub const FOCUSES: [(&str, [&str; 3]); 4] = [
    ("general", ["fly", "ship", "fight"]),
    ("flight", ["fly", "ship", "fight"]),
    ("systems", ["ship", "fly", "fight"]),
    ("combat", ["fight", "fly", "ship"]),
];

/// A ready-made panel by its id, or None.
pub fn ready_made(id: &str) -> Option<Json> {
    let (_, _, _, text) = READY_MADE.iter().find(|r| r.0 == id)?;
    match serde_json::from_str::<Json>(text).map_err(|e| PanelError::new(e.to_string(), "")).and_then(|v| clean(&v)) {
        Ok(p) => Some(p),
        Err(e) => {
            log::error!("the ready-made {id} panel couldn't be read: {e}");
            None
        }
    }
}

/// The focus a new MFD gets: n is its number from 0, of count. The first three are the left, centre and right MFD,
/// as the CarrierAce MFDs are given out.
pub fn focus_for(n: usize, count: usize) -> &'static str {
    if count <= 1 {
        return "general";
    }
    ["flight", "systems", "combat"].get(n).copied().unwrap_or("general")
}

pub fn presets() -> &'static Vec<Json> {
    static P: OnceLock<Vec<Json>> = OnceLock::new();
    P.get_or_init(|| serde_json::from_str::<Vec<Json>>(PRESETS_JSON).unwrap_or_default())
}

pub fn preset(id: &str) -> Option<&'static Json> {
    presets().iter().find(|p| p["id"].as_str() == Some(id))
}

/// Status lights: what the app can tell from telemetry, and how the button behaves.
pub const STATES: [(&str, &str, &[&str]); 16] = [
    (
        "gear",
        "Landing gear",
        &["Lit when the gear is down", "Blinks amber while it moves, but never in quantum travel"],
    ),
    ("vtol", "VTOL", &["Lit when VTOL is on", "Blinks amber while it moves, but never in quantum travel"]),
    (
        "transform",
        "Ship transform",
        &[
            "Lit when the game says it's deployed, such as wings unfolded",
            "Blinks amber while it moves, but never in quantum travel",
        ],
    ),
    ("weapons", "Weapons", &["Lit when the weapons have power"]),
    ("engines", "Thrusters", &["Lit when the thrusters have power"]),
    ("shields", "Shields", &["Lit when the shield generators and emitters both have power"]),
    ("flight_ready", "Flight ready", &["Lit when the ship and its thrusters have power"]),
    ("power_all", "All power", &["Lit when every system has power"]),
    ("lights", "Headlights", &["Lit when the headlights are on"]),
    ("light_amp", "Light amplification", &["Lit when light amplification is on"]),
    ("doors_locked", "Doors locked", &["Lit when the doors are locked", "Its words turn amber while they're unlocked"]),
    ("doors_open", "Doors open", &["Lit amber while a door is open"]),
    ("staggered_fire", "Staggered fire", &["Lit when staggered fire is on"]),
    ("gimbals_locked", "Gimbals locked", &["Lit when the gimbals are locked (fixed weapons)"]),
    ("landed", "Landed", &["Lit when you've landed"]),
    ("nav_mode", "NAV mode", &["Lit in NAV, dark in SCM", "Blinks amber while the ship changes over"]),
];

pub fn is_state(s: &str) -> bool {
    STATES.iter().any(|(n, _, _)| *n == s)
}

pub const COLORS: [(&str, &str, &str); 8] = [
    ("fg", "Main", "Values, and the buttons' labels"),
    ("info", "Softer", "The names of values, and status"),
    ("dim", "Dim", "Anything that's off, and the group lines"),
    ("accent", "Accent", "Gauges, lit buttons and what's on"),
    ("warn", "Caution", "Cautions, and gear or VTOL moving"),
    ("missile", "Missile", "The missile border and MISL CLR"),
    ("alert", "Alert", "HIT, faults and EJECT"),
    ("prompt", "Your next press", "Second-press prompts and the turret menu"),
];

pub fn color_title(name: &str) -> &'static str {
    COLORS.iter().find(|(n, _, _)| *n == name).map(|(_, t, _)| *t).unwrap_or("?")
}

pub fn themes() -> Json {
    let white = config::defaults()["colors"].clone();
    let Json::Object(green) = json!({
        "fg": [80, 255, 100], "info": [70, 205, 95], "dim": [40, 150, 60], "accent": [80, 255, 100],
        "warn": [255, 200, 40], "missile": [255, 130, 20], "alert": [255, 70, 50], "prompt": [226, 237, 226]
    }) else {
        return white;
    };
    // the cautions and alerts keep their colors, so they mean the same in every set
    let set = |fg: [u8; 3], info: [u8; 3], dim: [u8; 3]| {
        let mut colors = green.clone();
        colors.insert("fg".into(), json!(fg));
        colors.insert("info".into(), json!(info));
        colors.insert("dim".into(), json!(dim));
        colors.insert("accent".into(), json!(fg));
        colors
    };
    json!({
        "Clear white": white,
        "Hornet green": green,
        "Teal": set([95, 225, 240], [85, 205, 225], [45, 125, 145]),
        "Zeus blue": set([140, 190, 255], [115, 165, 235], [65, 100, 160]),
        "Cutlass sand": set([236, 204, 164], [200, 168, 130], [128, 104, 78]),
        "Prowler violet": set([205, 165, 255], [170, 135, 225], [105, 80, 150]),
    })
}

/// Makers, as the game may write them (its short code, or a word of the name), and each one's main color.
/// Nothing close to amber, orange or red: those mean a caution or an alert.
const MAKERS: [(&str, &[&str], Rgb); 17] = [
    ("Aegis", &["AEGS", "AEGIS"], (120, 205, 235)),
    ("Anvil", &["ANVL", "ANVIL"], (120, 240, 130)),
    ("Aopoa", &["XIAN", "XNAA", "AOPOA"], (110, 240, 205)),
    ("Argo", &["ARGO"], (200, 232, 120)),
    ("Banu", &["BANU"], (240, 170, 225)),
    ("Consolidated Outland", &["CNOU", "CONSOLIDATED"], (165, 200, 255)),
    ("Crusader", &["CRUS", "CRUSADER"], (140, 220, 255)),
    ("Drake", &["DRAK", "DRAKE"], (236, 204, 164)),
    ("Esperia", &["ESPR", "ESPERIA", "VNCL", "VANDUUL"], (205, 165, 255)),
    ("Gatac", &["GAMA", "GATAC"], (150, 240, 180)),
    ("Greycat", &["GRIN", "GREYCAT"], (215, 225, 150)),
    ("Kruger", &["KRIG", "KRUGER"], (205, 215, 230)),
    ("MISC", &["MISC", "MUSASHI"], (95, 225, 240)),
    ("Mirai", &["MRAI", "MIRAI"], (175, 185, 255)),
    ("Origin", &["ORIG", "ORIGIN"], (150, 236, 222)),
    ("RSI", &["RSI", "ROBERTS"], (92, 170, 255)),
    ("Tumbril", &["TMBL", "TUMBRIL"], (205, 215, 165)),
];

/// Whose ship it is, from the maker's name as the game gives it.
pub fn maker(name: &str) -> Option<&'static str> {
    let name = name.to_uppercase();
    let mut words = name.split(|c: char| !c.is_alphanumeric());
    words.find_map(|w| MAKERS.iter().find(|(_, names, _)| names.contains(&w)).map(|(n, _, _)| *n))
}

/// The accent a maker's ships use in place of the panel's own. The words and numbers stay as the panel has them.
pub fn maker_colors(maker: &str) -> Vec<(&'static str, Rgb)> {
    let Some((_, _, main)) = MAKERS.iter().find(|(n, _, _)| *n == maker) else { return vec![] };
    vec![("accent", *main)]
}

pub const STARTER: [(&str, &str); 25] = [
    ("1", "weapons_up"),
    ("i1", "weapons"),
    ("2", "weapons_down"),
    ("i2", "thrusters_up"),
    ("3", "thrusters"),
    ("i3", "thrusters_down"),
    ("4", "shields_up"),
    ("i4", "shields"),
    ("5", "shields_down"),
    ("6", "flight_ready"),
    ("7", "power_all"),
    ("9", "accept"),
    ("10", "atc"),
    ("11", "gear"),
    ("i9", "vtol"),
    ("12", "dock"),
    ("13", "headlights"),
    ("i11", "light_amp"),
    ("i12", "port_lock"),
    ("15", "doors"),
    ("16", "repair"),
    ("17", "eject"),
    ("19", "transform"),
    ("i16", "stagger"),
    ("20", "turrets"),
];

#[derive(Debug, Clone)]
pub struct PanelError {
    pub message: String,
    pub where_: String,
}

impl PanelError {
    pub fn new(message: impl Into<String>, where_: impl Into<String>) -> Self {
        PanelError { message: message.into(), where_: where_.into() }
    }
}

impl std::fmt::Display for PanelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<std::io::Error> for PanelError {
    fn from(e: std::io::Error) -> Self {
        PanelError::new(e.to_string(), "")
    }
}

type R<T> = Result<T, PanelError>;

fn err<T>(m: impl Into<String>, w: impl Into<String>) -> R<T> {
    Err(PanelError::new(m, w))
}

const RESERVED: [&str; 24] = [
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt0",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Is this a panel's id? It's also its file name, so it can only have these letters.
pub fn is_id(pid: &str) -> bool {
    let n = pid.chars().count();
    (1..=24).contains(&n)
        && pid.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !RESERVED.contains(&pid)
}

pub fn is_id_v(v: &Json) -> bool {
    v.as_str().map(is_id).unwrap_or(false)
}

/// Config key -> button: "4" -> "4" (green), "i4" -> "i4" (black, in a gap). None if unusable (18 is MENU).
pub fn button_id(key: &str) -> Option<String> {
    let k = key.trim().to_lowercase();
    let black = k.starts_with('i');
    let n: i64 = (if black { &k[1..] } else { &k[..] }).trim().parse().ok()?;
    if black {
        if (1..=16).contains(&n) {
            Some(format!("i{n}"))
        } else {
            None
        }
    } else if (1..=20).contains(&n) && n != MENU_OSB as i64 {
        Some(n.to_string())
    } else {
        None
    }
}

/// "LTRB" side and how far along a button is.
pub fn side(bid: &str) -> (char, f64) {
    if let Some(n) = bid.strip_prefix('i') {
        let n: i64 = n.parse().unwrap_or(1);
        ("LTRB".as_bytes()[((n - 1) / 4) as usize % 4] as char, ((n - 1) % 4) as f64 + 0.5)
    } else {
        let n: i64 = bid.parse().unwrap_or(1);
        ("LTRB".as_bytes()[((n - 1) / 5) as usize % 4] as char, ((n - 1) % 5) as f64)
    }
}

fn around(key: &str) -> (usize, f64) {
    let (s, k) = side(&button_id(key).unwrap_or_else(|| key.to_string()));
    ("LTRB".find(s).unwrap_or(0), k)
}

fn text(value: Option<&Json>, what: &str, where_: &str, longest: usize, lines: usize) -> R<String> {
    let v = value.cloned().unwrap_or(json!(""));
    let Some(v) = v.as_str() else { return err(format!("{what} must be text"), where_) };
    let t = layout::tidy_lines(v);
    if t.matches('\n').count() >= lines {
        return err(format!("{what} can have {lines} line{} at most", if lines == 1 { "" } else { "s" }), where_);
    }
    if t.split('\n').any(|p| p.chars().count() > longest) {
        return err(
            format!("{what} can have {longest} letters{} at most", if lines > 1 { " on each line" } else { "" }),
            where_,
        );
    }
    if !layout::printable(&t) {
        return err(format!("{what} has a character that can't be shown"), where_);
    }
    Ok(t)
}

/// A key combo, tidied up. "" means there isn't one yet.
pub fn combo(value: &Json, where_: &str) -> R<String> {
    let Some(v) = value.as_str().filter(|v| v.chars().count() <= 120) else {
        return err("That isn't a key combo", where_);
    };
    let c = v.to_lowercase().replace(' ', "");
    if c.is_empty() {
        return Ok(c);
    }
    let parsed = match keys::parse(&c) {
        Ok(p) => p,
        Err(e) => {
            let mut ch = e.chars();
            let cap = ch.next().map(|f| f.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default();
            return err(cap, where_);
        }
    };
    if parsed.len() > 6 {
        return err("Use 6 keys at most", where_);
    }
    let set: HashSet<_> = parsed.iter().collect();
    if set.len() != parsed.len() {
        return err("The same key is in there twice", where_);
    }
    Ok(c)
}

pub fn is_color(c: &Json) -> bool {
    c.as_array()
        .map(|a| a.len() == 3 && a.iter().all(|v| v.is_i64() && (0..=255).contains(&v.as_i64().unwrap())))
        .unwrap_or(false)
}

fn rgb(value: &Json, where_: &str) -> R<Json> {
    if !is_color(value) {
        return err("That isn't a color", where_);
    }
    Ok(value.clone())
}

fn get_bool(b: &Obj, k: &str) -> Json {
    b.get(k).cloned().unwrap_or(json!(false))
}

/// A button with only known settings, or a PanelError that says what's wrong.
pub fn clean_button(b: &Json, where_: &str) -> R<Json> {
    let Some(bo) = b.as_object() else { return err("That isn't a button", where_) };
    let mut bo = bo.clone();
    let mut out = Obj::new();
    out.insert("label".into(), json!(text(bo.get("label"), "The words", where_, MAX_LINE, MAX_LINES)?));
    let name = text(bo.get("name"), "The message", where_, MAX_NAME, 1)?;
    let in_game = get_bool(&bo, "in_game");
    let confirm = get_bool(&bo, "confirm");
    let choices = bo.get("choices").cloned().filter(|v| !v.is_null());
    let action = bo.get("action").cloned().filter(|v| !v.is_null());
    if let Some(a) = &action {
        if a.as_str() != Some("stopwatch") {
            return err("That isn't something the MFD can do", where_);
        }
    }
    let opens = bo.get("open").cloned().filter(|v| !v.is_null());
    if let Some(o) = &opens {
        if o.as_str() != Some("") && !is_id_v(o) {
            return err("That isn't a panel", where_);
        }
        bo.remove("state");
        bo.remove("on_foot");
    }
    for what in ["in_game", "on_foot"] {
        if !get_bool(&bo, what).is_boolean() {
            return err(format!("{what} must be on or off"), where_);
        }
    }
    if !(confirm.is_boolean() || confirm.as_str() == Some("off")) {
        return err("A second press is needed always, only to turn off, or never", where_);
    }
    let hold = text(bo.get("hold"), "The message for holding", where_, MAX_NAME, 1)?;
    if !get_bool(&bo, "hold_alone").is_boolean() {
        return err("hold_alone must be on or off", where_);
    }
    let kinds = [
        util::truthy(&in_game),
        util::truthy(&confirm),
        !hold.is_empty(),
        choices.as_ref().map(util::truthy).unwrap_or(false),
        action.as_ref().map(util::truthy).unwrap_or(false),
        opens.is_some(),
    ];
    if kinds.iter().filter(|x| **x).count() > 1 {
        return err("A button can only be one type", where_);
    }
    if let Some(ch) = &choices {
        let list = ch.as_array().filter(|l| (2..=MAX_CHOICES).contains(&l.len()));
        let Some(list) = list else { return err(format!("A menu needs 2 to {MAX_CHOICES} choices"), where_) };
        let mut cs = Vec::new();
        for c in list {
            cs.push(json!(combo(c, where_)?));
        }
        out.insert("choices".into(), Value::Array(cs));
    } else {
        let k = if util::truthy(&in_game) || action.is_some() || opens.is_some() {
            String::new()
        } else {
            combo(bo.get("keys").unwrap_or(&json!("")), where_)?
        };
        out.insert("keys".into(), json!(k));
    }
    if let Some(a) = action {
        out.insert("action".into(), a);
    }
    if let Some(o) = opens {
        out.insert("open".into(), o);
    }
    if !name.is_empty() {
        out.insert("name".into(), json!(name));
    }
    if util::truthy(&confirm) {
        out.insert("confirm".into(), confirm.clone());
    }
    if !hold.is_empty() {
        out.insert("hold".into(), json!(hold));
        if util::truthy(&get_bool(&bo, "hold_alone")) {
            out.insert("hold_alone".into(), json!(true));
        }
    }
    for what in ["in_game", "on_foot"] {
        if util::truthy(&get_bool(&bo, what)) {
            out.insert(what.into(), json!(true));
        }
    }
    if let Some(st) = bo.get("state").filter(|v| !v.is_null()) {
        match st.as_str() {
            Some(s) if is_state(s) => {
                out.insert("state".into(), json!(s));
            }
            _ => return err("That isn't a status light", where_),
        }
    }
    if let Some(c) = bo.get("color").filter(|v| !v.is_null()) {
        out.insert("color".into(), rgb(c, where_)?);
    }
    if let Some(sy) = bo.get("symbol").filter(|v| !v.is_null()) {
        match sy.as_str() {
            Some(s) if styles::is_choice("plus_minus", s) => {
                out.insert("symbol".into(), json!(s));
            }
            _ => return err("That isn't a + and - style", where_),
        }
    }
    if let Some(p) = bo.get("preset").filter(|v| !v.is_null()) {
        match p.as_str() {
            Some(s) if preset(s).is_some() => {
                out.insert("preset".into(), json!(s));
                if s == "eject" && out.get("confirm") != Some(&json!(true)) {
                    return err("Eject always needs two presses", where_);
                }
            }
            _ => return err("That isn't a preset", where_),
        }
    }
    Ok(Value::Object(out))
}

/// A copy of a panel with only known settings, or a PanelError that says what's wrong.
pub fn clean(data: &Json) -> R<Json> {
    let Some(d) = data.as_object() else { return err("That isn't a panel", "") };
    if !(d.get("format").map(|f| f.is_i64() && f.as_i64() == Some(FORMAT)).unwrap_or(false)) {
        return err("This panel was made by a different version of the app", "");
    }
    let mut name = text(d.get("name"), "The panel's name", "name", MAX_PANEL_NAME, 1)?;
    if name.is_empty() {
        name = "PANEL".into();
    }
    let buttons = d.get("buttons").cloned().unwrap_or(json!({}));
    let Some(bmap) = buttons.as_object().filter(|m| m.len() <= 36) else { return err("The buttons aren't right", "") };
    let mut list: Vec<(String, Json)> = Vec::new();
    for (key, b) in bmap {
        let short: String = key.chars().take(8).collect();
        if button_id(key).as_deref() != Some(key.as_str()) {
            return err(
                if key != "18" { format!("Button '{short}' can't be used") } else { "MENU can't be changed".into() },
                format!("button {short}"),
            );
        }
        list.push((key.clone(), clean_button(b, &format!("button {key}"))?));
    }
    list.sort_by(|a, b| around(&a.0).partial_cmp(&around(&b.0)).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = Obj::new();
    out.insert("format".into(), json!(FORMAT));
    out.insert("name".into(), json!(name));
    out.insert("buttons".into(), Value::Object(list.into_iter().collect()));
    let groups = d.get("groups").cloned().unwrap_or(json!([]));
    let Some(glist) = groups.as_array().filter(|g| g.len() <= 10) else {
        return err("The groups aren't right", "groups");
    };
    let mut taken: Vec<(char, f64, f64)> = Vec::new();
    let mut gout = Vec::new();
    let menu = side(&MENU_OSB.to_string());
    for pair in glist {
        let p = pair.as_array().filter(|p| p.len() == 2 && p.iter().all(|x| x.is_string()));
        let Some(p) = p else { return err("A group needs a first and a last button", "groups") };
        let a = p[0].as_str().unwrap();
        let bb = p[1].as_str().unwrap();
        let (ia, ib) = (button_id(a), button_id(bb));
        if ia.as_deref() != Some(a) || ib.as_deref() != Some(bb) {
            return err("A group uses a button that can't be used", "groups");
        }
        let ((s0, k0), (s1, k1)) = (side(a), side(bb));
        if s0 != s1 {
            return err("A group's first and last buttons must be on the same side", "groups");
        }
        if k0 == k1 {
            return err("A group needs two different buttons", "groups");
        }
        let pair = if k0 < k1 { json!([a, bb]) } else { json!([bb, a]) };
        let (low, high) = (k0.min(k1), k0.max(k1));
        if menu.0 == s0 && low <= menu.1 && menu.1 <= high {
            return err("A group can't include MENU", "groups");
        }
        if taken.iter().any(|(s, lo, hi)| *s == s0 && low <= *hi && *lo <= high) {
            return err("Two groups can't share a button", "groups");
        }
        taken.push((s0, low, high));
        gout.push(pair);
    }
    out.insert("groups".into(), Value::Array(gout));
    let colors = d.get("colors").cloned().unwrap_or(json!({}));
    let Some(cmap) = colors.as_object() else { return err("The colors aren't right", "colors") };
    let mut cout = Obj::new();
    for (k, _, _) in COLORS {
        let v = match cmap.get(k) {
            Some(c) => rgb(c, &format!("color {k}"))?,
            // panels from before there was an accent keep the look they have
            None if k == "accent" && cmap.contains_key("fg") => rgb(&cmap["fg"], "color fg")?,
            None => config::defaults()["colors"][k].clone(),
        };
        cout.insert(k.into(), v);
    }
    out.insert("colors".into(), Value::Object(cout));
    let style = d.get("style").cloned().unwrap_or(json!({}));
    let Some(smap) = style.as_object() else { return err("The style isn't right", "style") };
    for (k, v) in smap {
        if styles::choices(k).is_some() && !v.as_str().map(|s| styles::is_choice(k, s)).unwrap_or(false) {
            return err("That isn't one of the styles", format!("style {k}"));
        }
    }
    out.insert("style".into(), styles::clean(&style));
    let widgets = match d.get("widgets").filter(|v| !v.is_null()) {
        None => layout::default(),
        Some(w) => layout::clean(w).map_err(|e| PanelError::new(e, "widgets"))?,
    };
    out.insert("widgets".into(), widgets);
    match d.get("view").filter(|v| !v.is_null()) {
        None => {}
        Some(v) if v.as_str().and_then(crate::views::view).is_some() => {
            out.insert("view".into(), v.clone());
        }
        Some(_) => return err("That isn't one of the views", "widgets"),
    }
    Ok(Value::Object(out))
}

pub fn clean_set_name(name: &Json) -> R<String> {
    let Some(n) = name.as_str() else { return err("Give the color set a name", "sets") };
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return err("Give the color set a name", "sets");
    }
    if n.chars().count() > MAX_SET_NAME || !layout::printable(&n) {
        return err(format!("A color set's name can have {MAX_SET_NAME} letters at most"), "sets");
    }
    Ok(n)
}

/// Your color sets, as [{"name": ..., "colors": {...}}], or a PanelError.
pub fn clean_sets(data: &Json) -> R<Json> {
    let Some(list) = data.as_array().filter(|l| l.len() <= MAX_SETS) else {
        return err(format!("You can have {MAX_SETS} color sets at most"), "sets");
    };
    let mut taken: HashSet<String> = themes().as_object().unwrap().keys().map(|k| k.to_lowercase()).collect();
    let mut out = Vec::new();
    for item in list {
        let Some(io) = item.as_object() else { return err("That isn't a color set", "sets") };
        let name = clean_set_name(io.get("name").unwrap_or(&Value::Null))?;
        if taken.contains(&name.to_lowercase()) {
            return err(format!("There's already a color set called {name}"), "sets");
        }
        taken.insert(name.to_lowercase());
        let colors = io
            .get("colors")
            .and_then(|c| c.as_object())
            .filter(|c| COLORS.iter().all(|(k, _, _)| *k == "accent" || c.contains_key(*k)));
        let Some(colors) = colors else { return err("A color set needs every color", "sets") };
        let mut c = Obj::new();
        for (k, _, _) in COLORS {
            c.insert(k.into(), rgb(colors.get(k).unwrap_or(&colors["fg"]), "sets")?);
        }
        out.push(json!({"name": name, "colors": c}));
    }
    Ok(Value::Array(out))
}

/// The MFD's other controls, and what each one usually does.
pub const CONTROLS: [(&str, &str, &str); 8] = [
    ("mode_day", "DAY", "day: the screen's full range"),
    ("mode_ngt", "NGT", "night: a dimmer screen and button lights"),
    ("sym_up", "SYM up", "the previous panel"),
    ("sym_down", "SYM down", "the next panel"),
    ("cont_up", "CONT up", "more glow"),
    ("cont_down", "CONT down", "less glow"),
    ("gain_up", "GAIN up", "button lights brighter"),
    ("gain_down", "GAIN down", "button lights dimmer"),
];
pub const JOBS: [(&str, &str); 6] = [
    ("keys", "Send keys"),
    ("panel_next", "Show the next panel"),
    ("panel_prev", "Show the previous panel"),
    ("open", "Open a panel"),
    ("stopwatch", "Start and stop the stopwatch"),
    ("nothing", "Do nothing"),
];

pub fn clean_control(job: &Json, where_: &str) -> R<Json> {
    let does = job.get("does").and_then(|v| v.as_str()).filter(|d| JOBS.iter().any(|(j, _)| j == d));
    let Some(does) = does else { return err("That isn't something a control can do", where_) };
    let mut out = Obj::new();
    out.insert("does".into(), json!(does));
    if does == "keys" {
        out.insert("keys".into(), json!(combo(job.get("keys").unwrap_or(&json!("")), where_)?));
        let name = text(job.get("name"), "The message", where_, MAX_NAME, 1)?;
        if !name.is_empty() {
            out.insert("name".into(), json!(name));
        }
    } else if does == "open" {
        let opens = job.get("panel").cloned().unwrap_or(json!(""));
        if opens.as_str() != Some("") && !is_id_v(&opens) {
            return err("That isn't a panel", where_);
        }
        out.insert("panel".into(), opens);
    }
    Ok(Value::Object(out))
}

pub fn clean_controls(data: &Json) -> R<Json> {
    let Some(d) = data.as_object().filter(|d| d.keys().all(|k| CONTROLS.iter().any(|(c, _, _)| c == k))) else {
        return err("That isn't one of the MFD's controls", "controls");
    };
    let mut out = Obj::new();
    for (c, _, _) in CONTROLS {
        if let Some(v) = d.get(c).filter(|v| !v.is_null()) {
            out.insert(c.into(), clean_control(v, &format!("control {c}"))?);
        }
    }
    Ok(Value::Object(out))
}

pub fn tidy_controls(rules: &Json) -> Json {
    let mut out = Obj::new();
    for (c, _, _) in CONTROLS {
        if let Some(v) = rules.get(c).filter(|v| !v.is_null()) {
            if let Ok(x) = clean_control(v, "controls") {
                out.insert(c.into(), x);
            }
        }
    }
    Value::Object(out)
}

/// A new panel with the usual buttons, but no keys.
pub fn starter() -> Json {
    let mut buttons = Obj::new();
    for (k, p) in STARTER {
        let mut b = preset(p).map(|x| x["button"].clone()).unwrap_or(json!({}));
        b["preset"] = json!(p);
        if k == "i16" {
            b["label"] = json!("STG");
        }
        buttons.insert(k.into(), b);
    }
    clean(&json!({"format": FORMAT, "name": "SHIP", "groups": [["1", "2"], ["i2", "i3"], ["4", "5"], ["11", "12"], ["13", "i11"]],
                  "buttons": buttons})).expect("starter panel")
}

/// The panel a new setup starts with on switch position 1.
pub fn example() -> Json {
    match serde_json::from_str::<Json>(EXAMPLE_JSON)
        .map_err(|e| PanelError::new(e.to_string(), ""))
        .and_then(|v| clean(&v))
    {
        Ok(p) => p,
        Err(e) => {
            log::error!("the example panel couldn't be read, so a new setup starts with the usual layout: {e}");
            starter()
        }
    }
}

/// An empty panel, in another one's colors and style.
pub fn blank(name: &str, like: &Json) -> Json {
    clean(&json!({"format": FORMAT, "name": name, "colors": like["colors"], "style": like["style"],
                  "widgets": {"top": [], "middle": [], "bottom": []}}))
    .expect("blank panel")
}

pub fn is_blank(panel: &Json) -> bool {
    panel.get("view").is_none()
        && panel["buttons"].as_object().map(|b| b.is_empty()).unwrap_or(true)
        && !panel["widgets"].as_object().map(|w| w.values().any(util::truthy)).unwrap_or(false)
}

fn opt(b: &Json, k: &str) -> Json {
    b.get(k).cloned().unwrap_or(Value::Null)
}

/// The preset a button from older settings matches, or None.
pub fn which_preset(b: &Json) -> Option<String> {
    for p in presets() {
        let ours = &p["button"];
        let held = (opt(ours, "hold"), opt(ours, "hold_alone")) == (opt(b, "hold"), opt(b, "hold_alone"))
            || (util::truthy(&opt(ours, "hold_alone")) && !util::truthy(&opt(b, "hold")));
        if held
            && ["name", "state", "confirm", "in_game", "action"].iter().all(|k| opt(ours, k) == opt(b, k))
            && ours.get("choices").is_some() == b.get("choices").is_some()
            && ours.get("open").is_some() == b.get("open").is_some()
        {
            return p["id"].as_str().map(String::from);
        }
    }
    None
}

/// A panel from older settings (one config.json for everything).
pub fn from_settings(cfg: &Json) -> R<Json> {
    let mut buttons = Obj::new();
    if let Some(bm) = cfg["sc_keys"]["buttons"].as_object() {
        for (key, b) in bm {
            let (Some(bid), Some(bo)) = (button_id(key), b.as_object()) else { continue };
            let mut nb = Obj::new();
            for (k, v) in bo {
                if ["preset", "color", "symbol"].contains(&k.as_str()) {
                    continue;
                }
                if ["confirm", "in_game", "on_foot"].contains(&k.as_str()) && !util::truthy(v) {
                    continue;
                }
                nb.insert(k.clone(), v.clone());
            }
            let mut nb = Value::Object(nb);
            if let Some(p) = which_preset(&nb) {
                nb["preset"] = json!(p);
            }
            buttons.insert(bid, nb);
        }
    }
    let page = cfg.get("ship_page").cloned().unwrap_or(json!({}));
    let mut colors = Obj::new();
    if let Some(c) = cfg["colors"].as_object() {
        for (k, v) in c {
            if COLORS.iter().any(|(n, _, _)| n == k) {
                colors.insert(k.clone(), v.clone());
            }
        }
    }
    clean(
        &json!({"format": FORMAT, "name": "SHIP", "buttons": buttons, "groups": page.get("groups").cloned().unwrap_or(json!([])),
                  "widgets": page.get("widgets").cloned().unwrap_or(Value::Null), "colors": colors,
                  "view": page.get("view").cloned().unwrap_or(Value::Null),
                  "style": cfg.get("style").cloned().unwrap_or(json!({}))}),
    )
}

/// Put a panel into the app's settings.
pub fn apply(panel: &Json, cfg: &mut Json) {
    cfg["sc_keys"]["buttons"] = panel["buttons"].clone();
    if !cfg["ship_page"].is_object() {
        cfg["ship_page"] = json!({});
    }
    cfg["ship_page"]["groups"] = panel["groups"].clone();
    cfg["ship_page"]["widgets"] = panel["widgets"].clone();
    cfg["ship_page"]["name"] = panel["name"].clone();
    cfg["ship_page"]["view"] = panel.get("view").cloned().unwrap_or(Value::Null);
    if let (Some(c), Some(pc)) = (cfg["colors"].as_object_mut(), panel["colors"].as_object()) {
        for (k, v) in pc {
            c.insert(k.clone(), v.clone());
        }
    }
    cfg["style"] = panel["style"].clone();
}

/// WEAPONS, THRUSTERS and SHIELDS with their + and - fill one side of an MFD with black buttons, as (its button there,
/// what's on it, the green button it moves to on an MFD without any): a side each, with DOORS and LOCK in their old place.
const POWER_MOVES: [(&str, &str, &str); 11] = [
    ("1", "weapons_up", "1"),
    ("i1", "weapons", "2"),
    ("2", "weapons_down", "3"),
    ("i2", "thrusters_up", "8"),
    ("3", "thrusters", "9"),
    ("i3", "thrusters_down", "10"),
    ("4", "shields_up", "11"),
    ("i4", "shields", "12"),
    ("5", "shields_down", "13"),
    ("11", "doors", "4"),
    ("12", "port_lock", "5"),
];

/// A panel for an MFD with only green buttons, and the names of the buttons there's no room for. Its black ones move to
/// free green ones, on the same side if there's one.
pub fn on_green(panel: &Json) -> (Json, Vec<String>) {
    let mut out = panel.clone();
    let Some(had) = panel["buttons"].as_object().filter(|b| b.keys().any(|k| k.starts_with('i'))) else {
        return (out, Vec::new());
    };
    let mut buttons = had.clone();
    let mut moved: Vec<String> = Vec::new();
    let as_made = POWER_MOVES.iter().all(|(id, preset, to)| {
        had.get(*id).is_some_and(|b| b["preset"] == json!(preset))
            && (!had.contains_key(*to) || POWER_MOVES.iter().any(|m| m.0 == *to))
    });
    if as_made {
        for (id, _, _) in POWER_MOVES {
            buttons.remove(id);
        }
        for (id, _, to) in POWER_MOVES {
            buttons.insert(to.into(), had[id].clone());
            moved.push(id.into());
        }
    }
    // a + or - goes last: it says the least on its own
    let mut black: Vec<String> = buttons.keys().filter(|k| k.starts_with('i')).cloned().collect();
    black.sort_by_key(|k| {
        let preset = had[k]["preset"].as_str().unwrap_or("");
        (preset.ends_with("_up") || preset.ends_with("_down"), k[1..].parse().unwrap_or(0))
    });
    let mut left_out = Vec::new();
    for id in black {
        let Some(b) = buttons.remove(&id) else { continue };
        let side = (id[1..].parse::<u32>().unwrap_or(1).max(1) - 1) / 4;
        let mut free = (1..=20).filter(|n| *n != MENU_OSB && !buttons.contains_key(&n.to_string()));
        let to = free.clone().find(|n| (n - 1) / 5 == side).or_else(|| free.next());
        match to {
            Some(n) => drop(buttons.insert(n.to_string(), b)),
            None => left_out.push(title(&id, &b)),
        }
        moved.push(id);
    }
    out["buttons"] = Value::Object(buttons);
    if let Some(groups) = out["groups"].as_array_mut() {
        groups.retain(|g| {
            g.as_array().is_some_and(|ends| !ends.iter().any(|e| moved.iter().any(|m| Some(m.as_str()) == e.as_str())))
        });
    }
    (out, left_out)
}

/// Put a panel into the app's settings as the MFD in them can show it. How many buttons there's no room for.
pub fn apply_for(panel: &Json, cfg: &mut Json) -> usize {
    if !config::green_only(cfg) {
        apply(panel, cfg);
        return 0;
    }
    let (panel, left_out) = on_green(panel);
    if !left_out.is_empty() {
        let name = panel["name"].as_str().unwrap_or("");
        log::warn!("no room on this MFD for these buttons of {name}: {}", left_out.join(", "));
    }
    apply(&panel, cfg);
    left_out.len()
}

/// The app's settings with the saved panel in them.
pub fn load_settings(store: &Store, write: bool) -> std::io::Result<Json> {
    let mut cfg = config::load_config_in(&store.folder, false)?;
    if write && util::truthy(&cfg["sc_keys"]["buttons"]) && !store.original_path.exists() && !store.path.exists() {
        if let Err(e) = store.start_from(&cfg) {
            log::error!("config.json's buttons couldn't be made into a panel, so it's been left alone: {e}");
            return Ok(cfg);
        }
    }
    if write {
        if let Err(e) = store.set_up() {
            log::error!("your panels couldn't be set up: {e}");
        }
    }
    let (panel, message) = store.load(FIRST);
    if !message.is_empty() {
        log::warn!("{message}");
    }
    if write {
        config::save_config_in(&store.folder, &cfg);
    }
    if let Some(p) = panel {
        apply(&p, &mut cfg);
    }
    Ok(cfg)
}

// ---- things to point out ---------------------------------------------------------
const RISKY: [(&[&str], &str); 6] = [
    (&["lalt", "f4"], "closes the game"),
    (&["ralt", "f4"], "closes the game"),
    (&["lalt", "tab"], "switches to another window"),
    (&["lalt", "esc"], "switches to another window"),
    (&["lctrl", "esc"], "opens the Start menu"),
    (&["rctrl", "esc"], "opens the Start menu"),
];

pub fn combos(b: &Json) -> Vec<String> {
    if util::truthy(&opt(b, "in_game")) || util::truthy(&opt(b, "action")) || b.get("open").is_some() {
        return vec![];
    }
    if let Some(c) = b.get("choices").and_then(|c| c.as_array()) {
        return c.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect();
    }
    vec![b["keys"].as_str().unwrap_or("").to_string()]
}

/// A name for a button: "Button 6", or "Black button 6/7" for the one between 6 and 7.
pub fn place(key: &str) -> String {
    match key.strip_prefix('i') {
        None => format!("Button {key}"),
        Some(n) => {
            let n: i64 = n.parse().unwrap_or(1) - 1;
            let (sd, k) = (n / 4, n % 4);
            format!("Black button {}/{}", sd * 5 + k + 1, sd * 5 + k + 2)
        }
    }
}

pub fn title(key: &str, b: &Json) -> String {
    let label = b["label"].as_str().unwrap_or("");
    if !label.is_empty() && label != "+" && label != "-" {
        return label.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    b.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| place(key))
}

fn lin(v: f64) -> f64 {
    if v <= 10.0 {
        v / 3294.6
    } else {
        ((v / 255.0 + 0.055) / 1.055).powf(2.4)
    }
}

fn rgbf(c: &Json) -> [f64; 3] {
    let a = c.as_array().cloned().unwrap_or_default();
    [0, 1, 2].map(|i| a.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0))
}

/// How bright a color looks: 0 = black, 1 = white.
pub fn light(c: &Json) -> f64 {
    let [r, g, b] = rgbf(c).map(lin);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn lab(c: &Json) -> [f64; 3] {
    let [r, g, b] = rgbf(c).map(lin);
    let xyz = [
        (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505,
        0.2126 * r + 0.7152 * g + 0.0722 * b,
        (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089,
    ];
    let [x, y, z] = xyz.map(|v| if v > 0.008856 { v.powf(1.0 / 3.0) } else { 7.787 * v + 16.0 / 116.0 });
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// How different two colors look. Below about 25, they're easy to mix up at a glance.
pub fn difference(a: &Json, b: &Json) -> f64 {
    let (p, q) = (lab(a), lab(b));
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
}

fn note(notes: &mut Vec<Json>, where_: &str, text: String) {
    notes.push(json!({"where": where_, "text": text}));
}

/// Things worth pointing out. None of them stop a panel from being saved.
pub fn check(panel: &Json, library: Option<&BTreeMap<String, Json>>) -> Vec<Json> {
    let mut notes: Vec<Json> = Vec::new();
    let mut seen: Vec<(Vec<keys::Key>, String)> = Vec::new();
    let mut in_game: BTreeMap<String, String> = BTreeMap::new();
    if let Some(lib) = library {
        for other in lib.values() {
            if let Some(bm) = other["buttons"].as_object() {
                for (k, b) in bm {
                    if util::truthy(&opt(b, "in_game")) {
                        in_game.insert(k.clone(), title(k, b));
                    }
                }
            }
        }
    }
    let empty = Obj::new();
    let buttons = panel["buttons"].as_object().unwrap_or(&empty);
    for (key, b) in buttons {
        let where_ = format!("button {key}");
        let t = title(key, b);
        if b["label"].as_str().unwrap_or("").is_empty() {
            note(&mut notes, &where_, format!("{} has no words, so only its mark shows.", place(key)));
        }
        if b.get("open").and_then(|o| o.as_str()) == Some("") {
            note(&mut notes, &where_, format!("{t} needs a panel to open."));
        } else if let (Some(o), Some(lib)) = (b.get("open"), library) {
            if !lib.contains_key(o.as_str().unwrap_or("")) {
                note(&mut notes, &where_, format!("{t} opens a panel that's been deleted."));
            }
        }
        if let Some(other) = in_game.get(key) {
            if !util::truthy(&opt(b, "in_game")) {
                note(&mut notes, &where_, format!("Star Citizen reads {} itself on every panel, so this also does {other}. Use a different button.",
                    place(key).to_lowercase()));
            }
        }
        let all = combos(b);
        let used: Vec<&String> = all.iter().filter(|c| !c.is_empty()).collect();
        if used.len() < all.len() {
            note(
                &mut notes,
                &where_,
                format!("{t} still needs {}.", if b.get("choices").is_some() { "keys" } else { "a key" }),
            );
        }
        for c in &used {
            let mut parts = keys::parse(c).unwrap_or_default();
            parts.sort();
            parts.dedup();
            for (risky, why) in RISKY {
                if risky.iter().all(|k| keys::scan(k).map(|s| parts.contains(&s)).unwrap_or(false)) {
                    note(&mut notes, &where_, format!("{t} sends {}, which {why}.", pretty(c)));
                }
            }
            let first = match seen.iter().find(|(p, _)| *p == parts) {
                Some((_, k)) => k.clone(),
                None => {
                    seen.push((parts.clone(), key.clone()));
                    key.clone()
                }
            };
            if &first != key {
                let (mut a, mut z) = (t.clone(), title(&first, &buttons[&first]));
                if a == z {
                    a = format!("{a} ({})", place(key));
                    z = format!("{z} ({})", place(&first));
                }
                note(&mut notes, &where_, format!("{a} sends the same keys as {z}."));
            } else if used.iter().filter(|x| **x == *c).count() > 1
                && !notes
                    .iter()
                    .any(|n| n["text"].as_str().unwrap_or("").contains("more than once") && n["where"] == json!(where_))
            {
                note(&mut notes, &where_, format!("{t} uses {} more than once.", pretty(c)));
            }
        }
        if let Some(col) = b.get("color") {
            if light(col) < 0.12 {
                note(&mut notes, &where_, format!("{t}'s color may be too dark to read."));
            }
            for name in ["warn", "missile", "alert", "prompt"] {
                if difference(col, &panel["colors"][name]) < 25.0 {
                    note(
                        &mut notes,
                        &where_,
                        format!("{t}'s color looks like {}, which has its own meaning.", color_title(name)),
                    );
                    break;
                }
            }
        }
    }
    if let Some(lib) = library {
        if lib.values().filter(|o| o["name"] == panel["name"]).count() > 1 {
            note(
                &mut notes,
                "panels",
                format!("Another panel is called {} too.", panel["name"].as_str().unwrap_or("")),
            );
        }
    }
    let shown: Vec<Json> = layout::AREA_NAMES.iter().flat_map(|a| layout::area_items(&panel["widgets"], a)).collect();
    let types: Vec<&str> = shown.iter().map(|i| i["type"].as_str().unwrap_or("")).collect();
    let has_button = buttons.values().any(|b| b.get("action").and_then(|a| a.as_str()) == Some("stopwatch"));
    if !types.contains(&"warnings") && !is_blank(panel) && panel.get("view").is_none() {
        note(&mut notes, "widgets", "This panel doesn't show warnings. HIT and missile borders still appear.".into());
    }
    if types.contains(&"stopwatch") && !has_button && panel.get("view").is_none() {
        note(
            &mut notes,
            "widgets",
            "The stopwatch needs a button to start it. Add the Stopwatch preset to one.".into(),
        );
    }
    if shown.iter().any(|i| i["type"] == "note" && !util::truthy(&opt(i, "text"))) {
        note(&mut notes, "widgets", "A note is empty, so nothing shows there.".into());
    }
    let c = &panel["colors"];
    for (name, darkest) in
        [("fg", 0.2), ("info", 0.15), ("dim", 0.04), ("warn", 0.15), ("missile", 0.12), ("alert", 0.1), ("prompt", 0.5)]
    {
        if light(&c[name]) < darkest {
            note(&mut notes, &format!("color {name}"), format!("{} may be too dark to read.", color_title(name)));
        }
    }
    let names = ["fg", "warn", "missile", "alert", "prompt"];
    for (i, a) in names.iter().enumerate() {
        for bb in &names[i + 1..] {
            if difference(&c[*a], &c[*bb]) < 25.0 {
                note(
                    &mut notes,
                    &format!("color {bb}"),
                    format!("{} and {} look too alike.", color_title(a), color_title(bb)),
                );
            }
        }
    }
    if light(&c["dim"]) > 0.75 * light(&c["fg"]) {
        note(&mut notes, "color dim", "Dim is nearly as bright as Main, so it's hard to tell what's off.".into());
    }
    notes
}

fn key_names(k: &str) -> Option<String> {
    let m = match k {
        "lalt" => "Left Alt",
        "ralt" => "Right Alt",
        "lctrl" => "Left Ctrl",
        "rctrl" => "Right Ctrl",
        "lshift" => "Left Shift",
        "rshift" => "Right Shift",
        "lbracket" => "[",
        "rbracket" => "]",
        "semicolon" => ";",
        "apostrophe" => "'",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "minus" => "-",
        "equals" => "=",
        "grave" => "`",
        "esc" => "Esc",
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        "capslock" => "Caps Lock",
        "np_plus" => "Num +",
        "np_minus" => "Num -",
        "np_multiply" => "Num *",
        "np_divide" => "Num /",
        "np_period" => "Num .",
        "np_enter" => "Num Enter",
        _ => {
            if let Some(d) = k.strip_prefix("np") {
                if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) {
                    return Some(format!("Num {d}"));
                }
            }
            return None;
        }
    };
    Some(m.to_string())
}

pub fn key_name(key: &str) -> String {
    let k = keys::alias(key);
    key_names(k).unwrap_or_else(|| {
        if k.chars().count() <= 3 {
            k.to_uppercase()
        } else {
            let mut c = k.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
        }
    })
}

/// "ralt+l" -> "Right Alt + L".
pub fn pretty(combo: &str) -> String {
    if combo.is_empty() {
        return String::new();
    }
    combo.split('+').map(key_name).collect::<Vec<_>>().join(" + ")
}

/// The same, from what's actually given to the key sender.
pub fn pretty_sent(parsed: &[keys::Key]) -> String {
    parsed.iter().map(|k| key_name(keys::name_of(*k))).collect::<Vec<_>>().join(" + ")
}

// ---- files -------------------------------------------------------------------------
const WAITS: [f64; 5] = [0.02, 0.04, 0.08, 0.15, 0.3];

pub fn write(path: &Path, data: &Json) -> std::io::Result<()> {
    util::write_json_waits(path, data, &WAITS)
}

fn read_text(path: &Path) -> std::io::Result<String> {
    util::retry(&WAITS, || std::fs::read_to_string(path))
}

/// When a file in older/ was made, from its name: ("2026-12-01 18-00-00", 3). ("", 0) for a name that doesn't say.
fn made(name: &str) -> (String, u64) {
    let Some(stem) = name.strip_suffix(".json") else { return (String::new(), 0) };
    let parts: Vec<&str> = stem.rsplitn(4, ' ').collect();
    // try "... DATE TIME N" then "... DATE TIME"
    let is_date = |d: &str| {
        d.len() == 10
            && d.as_bytes()[4] == b'-'
            && d.as_bytes()[7] == b'-'
            && d.chars().filter(|c| c.is_ascii_digit()).count() == 8
    };
    let is_time = |t: &str| {
        t.len() == 8
            && t.as_bytes()[2] == b'-'
            && t.as_bytes()[5] == b'-'
            && t.chars().filter(|c| c.is_ascii_digit()).count() == 6
    };
    if parts.len() >= 4
        && is_date(parts[2])
        && is_time(parts[1])
        && !parts[0].is_empty()
        && parts[0].len() <= 9
        && parts[0].chars().all(|c| c.is_ascii_digit())
    {
        return (format!("{} {}", parts[2], parts[1]), parts[0].parse().unwrap_or(1));
    }
    if parts.len() >= 3 && is_date(parts[1]) && is_time(parts[0]) {
        return (format!("{} {}", parts[1], parts[0]), 1);
    }
    (String::new(), 0)
}

pub fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(data)
}

/// Rename a file, never replacing one that's already there.
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (a, b) = (util::wide(&from.to_string_lossy()), util::wide(&to.to_string_lossy()));
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// The order of your library: the first panel, then the rest as they were added.
fn order(pid: &str) -> (bool, u64, String) {
    let num = pid.rsplit_once('-').and_then(|(_, n)| {
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
            n.parse().ok()
        } else {
            None
        }
    });
    (pid != FIRST, num.unwrap_or(0), pid.to_string())
}

pub fn sort_ids(ids: &mut [String]) {
    ids.sort_by_key(|a| order(a));
}

/// Parse "deleted <id> YYYY-MM-DD HH-MM-SS[ N].json" -> (id, "YYYY-MM-DD HH:MM:SS").
pub fn kept_deleted(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix("deleted ")?.strip_suffix(".json")?;
    let (pid, rest) = rest.split_once(' ')?;
    if pid.is_empty()
        || pid.len() > 24
        || !pid.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    let mut it = rest.split(' ');
    let date = it.next()?;
    let time = it.next()?;
    if let Some(n) = it.next() {
        if n.is_empty() || n.len() > 3 || !n.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    if it.next().is_some() {
        return None;
    }
    let db = date.as_bytes();
    let tb = time.as_bytes();
    let dig = |s: &[u8], idx: &[usize]| idx.iter().all(|&i| s.get(i).map(|c| c.is_ascii_digit()).unwrap_or(false));
    if db.len() != 10 || db[4] != b'-' || db[7] != b'-' || !dig(db, &[0, 1, 2, 3, 5, 6, 8, 9]) {
        return None;
    }
    if tb.len() != 8 || tb[2] != b'-' || tb[5] != b'-' || !dig(tb, &[0, 1, 3, 4, 6, 7]) {
        return None;
    }
    Some((pid.to_string(), format!("{date} {}:{}:{}", &time[0..2], &time[3..5], &time[6..8])))
}

fn list_json(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
                .collect()
        })
        .unwrap_or_default()
}

fn fname(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Your files, all inside my-setup (the user guide lists them).
#[derive(Clone)]
pub struct Store {
    pub folder: PathBuf,
    pub panels: PathBuf,
    pub drafts: PathBuf,
    pub older: PathBuf,
    pub original_path: PathBuf,
    pub switch_path: PathBuf,
    pub auto_path: PathBuf,
    pub controls_path: PathBuf,
    pub sets_path: PathBuf,
    pub path: PathBuf,
}

impl Store {
    pub fn new(folder: &Path) -> Self {
        Store {
            folder: folder.to_path_buf(),
            panels: folder.join("panels"),
            drafts: folder.join("drafts"),
            older: folder.join("older"),
            original_path: folder.join("original").join("ship.json"),
            switch_path: folder.join("switch.json"),
            auto_path: folder.join("auto.json"),
            controls_path: folder.join("controls.json"),
            sets_path: folder.join("colors.json"),
            path: folder.join("panels").join(format!("{FIRST}.json")),
        }
    }

    pub fn default_store() -> Self {
        Store::new(util::data())
    }

    pub fn file(&self, pid: &str) -> R<PathBuf> {
        if !is_id(pid) {
            return err("That isn't a panel", "");
        }
        Ok(self.panels.join(format!("{pid}.json")))
    }

    pub fn draft_file(&self, pid: &str) -> R<PathBuf> {
        Ok(self.drafts.join(fname(&self.file(pid)?)))
    }

    pub fn read(path: &Path) -> R<Json> {
        let t = read_text(path)?;
        let v: Json =
            serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| PanelError::new(e.to_string(), ""))?;
        clean(&v)
    }

    /// Put a new file in older/. It never replaces one that's there. Returns its name.
    pub fn keep(&self, name: &str, put: &dyn Fn(&Path) -> std::io::Result<()>) -> std::io::Result<String> {
        std::fs::create_dir_all(&self.older)?;
        let (y, mo, d, h, mi, s, _) = util::local_now();
        let stamp = format!("{y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}");
        let name = format!("{name} {stamp}");
        let mut k = list_json(&self.older)
            .iter()
            .map(|f| fname(f))
            .filter(|n| n.starts_with(&name))
            .map(|n| made(&n))
            .filter(|(m, _)| *m == stamp)
            .map(|(_, n)| n)
            .max()
            .unwrap_or(0)
            + 1;
        let mut busy = 0;
        loop {
            let path = self.older.join(format!("{name}{}.json", if k > 1 { format!(" {k}") } else { String::new() }));
            match put(&path) {
                Ok(()) => return Ok(fname(&path)),
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        || e.raw_os_error() == Some(183)
                        || e.raw_os_error() == Some(80) =>
                {
                    k += 1
                }
                Err(e) if util::is_permission(&e) => {
                    busy += 1;
                    if busy > 20 {
                        return Err(e);
                    }
                    util::sleep(0.01 * busy as f64);
                    k += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Copy a file that can't be read, once. Returns what to say about it.
    fn keep_unreadable(&self, path: &Path) -> String {
        let r = (|| -> std::io::Result<String> {
            let data = util::retry(&WAITS, || std::fs::read(path))?;
            let prefix = format!("unreadable {} ", stem(path));
            let same = list_json(&self.older)
                .into_iter()
                .find(|f| fname(f).starts_with(&prefix) && std::fs::read(f).map(|d| d == data).unwrap_or(false));
            match same {
                Some(f) => Ok(fname(&f)),
                None => self.keep(&format!("unreadable {}", stem(path)), &|new| write_new(new, &data)),
            }
        })();
        match r {
            Ok(name) => format!(" The file was kept as {name}."),
            Err(e) => {
                log::warn!("couldn't keep a copy of {}: {e}", fname(path));
                String::new()
            }
        }
    }

    /// A panel's earlier saved versions, oldest first.
    fn versions(&self, pid: &str) -> Vec<PathBuf> {
        let prefix = format!("{pid} ");
        let mut v: Vec<PathBuf> = list_json(&self.older)
            .into_iter()
            .filter(|f| {
                let n = fname(f);
                n.strip_prefix(&prefix)
                    .map(|r| {
                        r.len() >= 5 && r.as_bytes()[..4].iter().all(|c| c.is_ascii_digit()) && r.as_bytes()[4] == b'-'
                    })
                    .unwrap_or(false)
            })
            .collect();
        v.sort_by_key(|f| (made(&fname(f)), fname(f)));
        v
    }

    /// The first time, put the panels for this MFD's focus (config.json's "focus") on positions 1, 2 and 3. A panel
    /// you started with (older settings) stays on position 1.
    pub fn set_up(&self) -> R<()> {
        if self.switch_path.exists() {
            return Ok(());
        }
        let focus = util::read_json(&self.folder.join("config.json"))
            .and_then(|c| c["focus"].as_str().map(String::from))
            .unwrap_or_default();
        let picks = FOCUSES.iter().find(|f| f.0 == focus).map(|f| f.1).unwrap_or(FOCUSES[0].1);
        // a panel made from older settings (original/) or already there stays first; else the focus's own
        let had = self.file(FIRST)?.exists() || self.original_path.exists();
        let first =
            if had { self.load(FIRST).0 } else { None }.or_else(|| ready_made(picks[0])).unwrap_or_else(example);
        let other = |n: usize| ready_made(picks[n]).unwrap_or_else(|| blank(&format!("PANEL {}", n + 1), &first));
        for (pid, panel) in [(FIRST, first.clone()), ("panel-2", other(1)), ("panel-3", other(2))] {
            let f = self.file(pid)?;
            if !f.exists() {
                write(&f, &panel)?;
            }
        }
        let ids = self.ids();
        self.save_switch(&Store::tidy_switch(&Value::Null, &ids), &ids)?;
        Ok(())
    }

    /// The id of every panel in your library, in order.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = list_json(&self.panels).iter().map(|f| stem(f)).filter(|s| is_id(s)).collect();
        sort_ids(&mut ids);
        ids
    }

    /// (a saved panel, a message if something went wrong).
    pub fn load(&self, pid: &str) -> (Option<Json>, String) {
        let Ok(path) = self.file(pid) else { return (None, String::new()) };
        if !path.exists() {
            return (if pid == FIRST { Some(self.original()) } else { None }, String::new());
        }
        let problem = match Store::read(&path) {
            Ok(p) => return (Some(p), String::new()),
            Err(e) => format!("{} couldn't be read ({}).{}", fname(&path), e, self.keep_unreadable(&path)),
        };
        for older in self.versions(pid).iter().rev() {
            if let Ok(p) = Store::read(older) {
                return (Some(p), format!("{problem} This is the version saved before it."));
            }
        }
        if pid == FIRST {
            return (Some(self.original()), format!("{problem} This is the panel you started with."));
        }
        (None, format!("{problem} There's no earlier version, so it isn't in your library."))
    }

    /// ({id: panel}, [messages]). There's always at least one panel. Kept in library order.
    pub fn library(&self) -> (Vec<(String, Json)>, Vec<String>) {
        let mut out = Vec::new();
        let mut problems = Vec::new();
        for pid in self.ids() {
            let (panel, message) = self.load(&pid);
            if let Some(p) = panel {
                out.push((pid, p));
            }
            if !message.is_empty() {
                problems.push(message);
            }
        }
        if out.is_empty() {
            out.push((FIRST.to_string(), self.original()));
        }
        (out, problems)
    }

    pub fn save(&self, panel: &Json, pid: &str) -> R<Json> {
        let panel = clean(panel)?;
        let path = self.file(pid)?;
        if path.exists() {
            let before = util::retry(&WAITS, || std::fs::read(&path))?;
            self.keep(pid, &|new| write_new(new, &before))?;
        }
        write(&path, &panel)?;
        let v = self.versions(pid);
        if v.len() > KEEP_OLDER {
            for old in &v[..v.len() - KEEP_OLDER] {
                if let Err(e) = std::fs::remove_file(old) {
                    log::info!("couldn't remove {}: {e}", fname(old));
                }
            }
        }
        Ok(panel)
    }

    /// An id that has never been used.
    pub fn new_id(&self) -> String {
        let mut used = vec![1u64];
        for folder in [&self.panels, &self.drafts, &self.older] {
            for f in list_json(folder) {
                let s = stem(&f);
                for word in s.split(char::is_whitespace) {
                    if let Some(n) = word.strip_prefix("panel-") {
                        if (1..=6).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()) {
                            used.push(n.parse().unwrap_or(0));
                        }
                    }
                }
            }
        }
        format!("panel-{}", used.iter().max().unwrap() + 1)
    }

    /// Add a new panel to your library. Returns its id.
    pub fn add(&self, panel: &Json) -> R<String> {
        let panel = clean(panel)?;
        if self.ids().len() >= MAX_PANELS {
            return err(format!("You can have {MAX_PANELS} panels. Delete one first"), "");
        }
        let pid = self.new_id();
        write(&self.file(&pid)?, &panel)?;
        Ok(pid)
    }

    /// Take a panel out of your library. It's kept in older/, so it can be put back. Returns its file name there.
    pub fn delete(&self, pid: &str) -> R<String> {
        let path = self.file(pid)?;
        if !path.exists() {
            return err("That panel isn't in your library any more", "");
        }
        let name =
            match self.keep(&format!("deleted {pid}"), &|new| util::retry(&WAITS, || rename_noreplace(&path, new))) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return err("That panel isn't in your library any more", "")
                }
                Err(e) => return Err(e.into()),
            };
        let kept = self.older.join(&name);
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&kept) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Ok(name)
    }

    /// The panels deleted most recently, newest first: [{"file", "name", "when"}, ...].
    pub fn deleted(&self, most: usize) -> Vec<Json> {
        let mut found: Vec<(String, u128, PathBuf)> = Vec::new();
        for f in list_json(&self.older) {
            if let Some((_, when)) = kept_deleted(&fname(&f)) {
                let m = std::fs::metadata(&f)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                found.push((when, m, f));
            }
        }
        found.sort_by(|a, b| b.cmp(a));
        let mut out = Vec::new();
        for (when, _, f) in found {
            if out.len() == most {
                break;
            }
            if let Ok(p) = Store::read(&f) {
                out.push(json!({"file": fname(&f), "name": p["name"], "when": when}));
            }
        }
        out
    }

    /// Put a deleted panel back in your library. Returns its id.
    pub fn restore(&self, name: &str) -> R<String> {
        let found = kept_deleted(name);
        let path = self.older.join(name);
        let Some((mut pid, _)) = found.filter(|_| path.is_file()) else {
            return err("That panel isn't there any more", "");
        };
        let panel = Store::read(&path)?;
        if self.ids().len() >= MAX_PANELS {
            return err(format!("You can have {MAX_PANELS} panels. Delete one first"), "");
        }
        if !is_id(&pid) || self.file(&pid)?.exists() {
            pid = self.new_id();
        }
        write(&self.file(&pid)?, &panel)?;
        let _ = std::fs::remove_file(&path);
        Ok(pid)
    }

    /// The panels on each position: {"1": [id, ...], ...}.
    pub fn tidy_switch(data: &Json, ids: &[String]) -> Json {
        let positions = data.get("positions").filter(|p| p.is_object()).cloned().unwrap_or(json!({}));
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for pos in POSITIONS {
            let mut chosen: Vec<String> = Vec::new();
            if let Some(l) = positions.get(pos).and_then(|v| v.as_array()) {
                for p in l {
                    if let Some(s) = p.as_str() {
                        if ids.iter().any(|i| i == s) && !chosen.iter().any(|c| c == s) {
                            chosen.push(s.to_string());
                        }
                    }
                }
            }
            chosen.truncate(MAX_ON_POSITION);
            out.push((pos.to_string(), chosen));
        }
        for (i, usual) in [FIRST, "panel-2", "panel-3"].iter().enumerate() {
            if out[i].1.is_empty() && !ids.is_empty() {
                let taken: HashSet<String> = out.iter().flat_map(|(_, c)| c.clone()).collect();
                let pick = std::iter::once(usual.to_string())
                    .chain(ids.iter().cloned())
                    .find(|p| ids.contains(p) && !taken.contains(p))
                    .unwrap_or_else(|| ids[0].clone());
                out[i].1 = vec![pick];
            }
        }
        Value::Object(out.into_iter().map(|(k, v)| (k, json!(v))).collect())
    }

    fn read_file_json(&self, path: &Path, what: &str) -> Json {
        match read_text(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(_) => Value::Null,
            Ok(t) => match serde_json::from_str::<Json>(t.trim_start_matches('\u{feff}')) {
                Ok(v) => v,
                Err(e) => {
                    log::warn!("{what} couldn't be read ({e}).{}", self.keep_unreadable(path));
                    Value::Null
                }
            },
        }
    }

    pub fn switch(&self, ids: &[String]) -> Json {
        Store::tidy_switch(&self.read_file_json(&self.switch_path, "switch.json"), ids)
    }

    pub fn save_switch(&self, positions: &Json, ids: &[String]) -> R<Json> {
        let Some(pm) = positions.as_object().filter(|p| p.len() == 3 && POSITIONS.iter().all(|k| p.contains_key(*k)))
        else {
            return err("The switch has positions 1, 2 and 3", "switch");
        };
        for (pos, chosen) in pm {
            let Some(l) = chosen.as_array().filter(|l| l.iter().all(|x| x.is_string())) else {
                return err("The switch isn't right", "switch");
            };
            if l.is_empty() {
                return err(format!("Position {pos} needs at least one panel"), "switch");
            }
            if l.len() > MAX_ON_POSITION {
                return err(format!("A position can have {MAX_ON_POSITION} panels at most"), "switch");
            }
            let set: HashSet<&str> = l.iter().filter_map(|x| x.as_str()).collect();
            if set.len() != l.len() {
                return err(format!("That panel is already on position {pos}"), "switch");
            }
            if !l.iter().all(|x| ids.iter().any(|i| Some(i.as_str()) == x.as_str())) {
                return err("That panel isn't in your library any more", "switch");
            }
        }
        let out: Obj = POSITIONS.iter().map(|p| (p.to_string(), pm[*p].clone())).collect();
        let out = Value::Object(out);
        write(&self.switch_path, &json!({"format": FORMAT, "positions": out}))?;
        Ok(out)
    }

    pub fn tidy_auto(data: &Json, ids: &[String]) -> Json {
        let positions = data.get("positions").filter(|p| p.is_object()).cloned().unwrap_or(json!({}));
        let mut out = Obj::new();
        for pos in POSITIONS {
            let mut kept = Obj::new();
            if let Some(rules) = positions.get(pos).and_then(|r| r.as_object()) {
                for (key, pid) in rules {
                    let Some(key) = situation::clean_key(key) else { continue };
                    let ships = kept.keys().filter(|k| k.starts_with("ship:")).count();
                    if !kept.contains_key(&key)
                        && pid.as_str().map(|p| ids.iter().any(|i| i == p)).unwrap_or(false)
                        && (!key.starts_with("ship:") || ships < MAX_SHIP_RULES)
                    {
                        kept.insert(key, pid.clone());
                    }
                }
            }
            out.insert(pos.into(), Value::Object(kept));
        }
        Value::Object(out)
    }

    pub fn auto(&self, ids: &[String]) -> Json {
        Store::tidy_auto(&self.read_file_json(&self.auto_path, "auto.json"), ids)
    }

    pub fn save_auto(&self, positions: &Json, ids: &[String]) -> R<Json> {
        let Some(pm) = positions.as_object().filter(|p| p.len() == 3 && POSITIONS.iter().all(|k| p.contains_key(*k)))
        else {
            return err("The switch has positions 1, 2 and 3", "auto");
        };
        for rules in pm.values() {
            let Some(r) = rules.as_object() else { return err("That isn't right", "auto") };
            for (key, pid) in r {
                if situation::clean_key(key).as_deref() != Some(key.as_str()) {
                    return err("That isn't a situation", "auto");
                }
                if !pid.as_str().map(|p| ids.iter().any(|i| i == p)).unwrap_or(false) {
                    return err("That panel isn't in your library any more", "auto");
                }
            }
            if r.keys().filter(|k| k.starts_with("ship:")).count() > MAX_SHIP_RULES {
                return err(format!("A position can have {MAX_SHIP_RULES} ships at most"), "auto");
            }
        }
        let out = Value::Object(POSITIONS.iter().map(|p| (p.to_string(), pm[*p].clone())).collect());
        write(&self.auto_path, &json!({"format": FORMAT, "positions": out}))?;
        Ok(out)
    }

    pub fn controls(&self) -> Json {
        let data = self.read_file_json(&self.controls_path, "controls.json");
        tidy_controls(data.get("controls").unwrap_or(&Value::Null))
    }

    pub fn save_controls(&self, rules: &Json) -> R<Json> {
        let rules = clean_controls(rules)?;
        write(&self.controls_path, &json!({"format": FORMAT, "controls": rules}))?;
        Ok(rules)
    }

    /// (your color sets, a message if something went wrong)
    pub fn load_sets(&self) -> (Json, String) {
        if !self.sets_path.exists() {
            return (json!([]), String::new());
        }
        let r = read_text(&self.sets_path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Json>(t.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()))
            .and_then(|v| clean_sets(&v).map_err(|e| e.message));
        match r {
            Ok(s) => (s, String::new()),
            Err(e) => {
                (json!([]), format!("Your color sets couldn't be read ({e}).{}", self.keep_unreadable(&self.sets_path)))
            }
        }
    }

    pub fn save_sets(&self, sets: &Json) -> R<Json> {
        let sets = clean_sets(sets)?;
        write(&self.sets_path, &sets)?;
        Ok(sets)
    }

    pub fn original(&self) -> Json {
        if self.original_path.exists() {
            if let Ok(p) = Store::read(&self.original_path) {
                return p;
            }
        }
        example()
    }

    pub fn start_from(&self, cfg: &Json) -> R<Json> {
        if self.original_path.exists() {
            return err(format!("{} already exists", self.original_path.display()), "");
        }
        let panel = from_settings(cfg)?;
        write(&self.original_path, &panel)?;
        Ok(panel)
    }
}

// ---- a backup ------------------------------------------------------------------------
pub const BACKUP: i64 = 1;
pub const BACKUP_SETTINGS: [&str; 17] = [
    "auto",
    "power_down",
    "off_after",
    "wake",
    "lights",
    "flash",
    "animation",
    "signal_lost",
    "effects",
    "auto_panels",
    "ship_colors",
    "sound",
    "volume",
    "alert_hit",
    "alert_missile",
    "link_style",
    "clock",
];

fn small_word(s: &str) -> bool {
    (1..=12).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// A backup's settings, as what the Settings tab would ask the MFD app for.
pub fn backup_commands(settings: &Json) -> Vec<String> {
    let Some(s) = settings.as_object() else { return vec![] };
    let mut out = Vec::new();
    for (key, command) in [
        ("auto", "auto"),
        ("power_down", "power-down"),
        ("animation", "animation"),
        ("signal_lost", "signal-lost"),
        ("auto_panels", "auto-panels"),
        ("ship_colors", "ship-colors"),
    ] {
        if let Some(b) = s.get(key).and_then(|v| v.as_bool()) {
            out.push(format!("{command}:{}", if b { "on" } else { "off" }));
        }
    }
    for (key, command) in [
        ("off_after", "off_after"),
        ("wake", "wake"),
        ("lights", "lights"),
        ("flash", "flash"),
        ("volume", "sound-volume"),
    ] {
        if let Some(v) = s.get(key).filter(|v| v.is_i64() || v.is_u64()).and_then(|v| v.as_i64()) {
            if (0..=100000).contains(&v) {
                out.push(format!("{command}:{v}"));
            }
        }
    }
    if let Some(e) = s.get("effects").and_then(|e| e.as_object()) {
        for name in crate::effects::NAMES {
            if let Some(b) = e.get(name).and_then(|v| v.as_bool()) {
                out.push(format!("effect:{name}:{}", if b { "on" } else { "off" }));
            }
        }
    }
    for (key, command) in [
        ("sound", "sound"),
        ("alert_hit", "alert-hit"),
        ("alert_missile", "alert-missile"),
        ("link_style", "link-style"),
        ("clock", "clock"),
    ] {
        if let Some(v) = s.get(key).and_then(|v| v.as_str()) {
            if small_word(v) {
                out.push(format!("{command}:{v}"));
            }
        }
    }
    out
}

/// Everything in a backup file, checked, or a PanelError.
pub fn clean_backup(data: &Json) -> R<Json> {
    let Some(d) = data.as_object().filter(|d| d.contains_key("sc_mfd_backup")) else {
        return err("That isn't an SC MFD backup file", "backup");
    };
    if !(d["sc_mfd_backup"].is_i64() && d["sc_mfd_backup"].as_i64() == Some(BACKUP)) {
        return err("This backup was made by a different version of the app", "backup");
    }
    let Some(raw) = d.get("panels").and_then(|p| p.as_object()).filter(|p| !p.is_empty()) else {
        return err("This backup has no panels in it", "backup");
    };
    if raw.len() > MAX_PANELS {
        return err(format!("This backup has more than {MAX_PANELS} panels"), "backup");
    }
    let mut found: Vec<(String, Json)> = Vec::new();
    let mut original = Value::Null;
    let r = (|| -> R<()> {
        for (pid, panel) in raw {
            if !is_id(pid) {
                return err("its name in the file isn't one a panel can have", "");
            }
            found.push((pid.clone(), clean(panel)?));
        }
        if let Some(o) = d.get("original").filter(|v| !v.is_null()) {
            original = clean(o)?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        return err(format!("A panel in this backup can't be used ({e})"), "backup");
    }
    found.sort_by_key(|(a, _)| order(a));
    let ids: Vec<String> = found.iter().map(|(p, _)| p.clone()).collect();
    let words = |v: Option<&Json>| -> String {
        v.and_then(|x| x.as_str()).unwrap_or("").chars().take(40).filter(|c| !c.is_control()).collect()
    };
    Ok(json!({
        "panels": Value::Object(found.into_iter().collect()),
        "original": original,
        "switch": Store::tidy_switch(&json!({"positions": d.get("switch").cloned().unwrap_or(Value::Null)}), &ids),
        "auto": Store::tidy_auto(&json!({"positions": d.get("auto").cloned().unwrap_or(Value::Null)}), &ids),
        "controls": tidy_controls(d.get("controls").unwrap_or(&Value::Null)),
        "colors": clean_sets(d.get("colors").unwrap_or(&json!([])))?,
        "editor": d.get("editor").filter(|e| e.is_object()).cloned().unwrap_or(json!({})),
        "commands": backup_commands(d.get("settings").unwrap_or(&Value::Null)),
        "made": words(d.get("made")),
        "app": words(d.get("app")),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makers_are_known_by_code_and_name() {
        for (text, who) in [
            ("ANVL", Some("Anvil")),
            ("Roberts Space Industries", Some("RSI")),
            ("Musashi Industrial & Starflight Concern", Some("MISC")),
            ("DRAKE INTERPLANETARY", Some("Drake")),
            ("", None),
            ("ORIGINAL", None),
        ] {
            assert_eq!(maker(text), who, "{text}");
        }
        for (name, _, _) in MAKERS {
            assert_eq!(maker_colors(name).len(), 1, "{name}");
        }
    }

    #[test]
    fn example_and_starter_are_clean() {
        let e = example();
        assert_eq!(e["name"], json!("MIXED"));
        let s = starter();
        assert_eq!(s["buttons"]["i16"]["label"], json!("STG"));
        assert_eq!(clean(&e).unwrap(), e);
    }

    #[test]
    fn every_focus_has_its_panels() {
        for (id, name, _, _) in READY_MADE {
            let p = ready_made(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(p["name"], json!(name));
            assert_eq!(clean(&p).unwrap(), p, "{id} isn't clean");
        }
        for (focus, picks) in FOCUSES {
            assert!(picks.iter().all(|p| p.is_empty() || READY_MADE.iter().any(|r| r.0 == *p)), "{focus}");
        }
        assert_eq!(focus_for(0, 1), "general");
        assert_eq!(
            [focus_for(0, 3), focus_for(1, 3), focus_for(2, 3), focus_for(3, 4)],
            ["flight", "systems", "combat", "general"]
        );
    }

    #[test]
    fn an_mfd_without_black_buttons_gets_every_button_it_has_room_for() {
        let count = |p: &Json| p["buttons"].as_object().unwrap().len();
        for id in ["fly", "ship", "fight"] {
            let p = ready_made(id).unwrap();
            let (green, left_out) = on_green(&p);
            assert!(left_out.is_empty(), "{id}");
            assert_eq!(count(&green), count(&p), "{id}");
            assert_eq!(clean(&green).unwrap(), green, "{id} isn't clean");
            assert!(green["buttons"].as_object().unwrap().keys().all(|k| !k.starts_with('i')), "{id}");
        }
        let (ship, _) = on_green(&ready_made("ship").unwrap());
        let at = |id: &str| ship["buttons"][id]["preset"].as_str().unwrap_or("").to_string();
        assert_eq!([at("8"), at("9"), at("10")], ["thrusters_up", "thrusters", "thrusters_down"]);
        assert_eq!([at("4"), at("5"), at("16")], ["doors", "port_lock", "repair"]);
        // MIXED has more than there's room for: the ones left out are counted, and nothing is put on MENU
        let mixed = ready_made("mixed").unwrap();
        let (green, left_out) = on_green(&mixed);
        assert_eq!(count(&green) + left_out.len(), count(&mixed));
        assert_eq!(count(&green), 19);
        assert!(!left_out.is_empty() && green["buttons"]["18"].is_null());
        assert_eq!(clean(&green).unwrap(), green);
    }

    #[test]
    fn a_new_mfd_starts_with_its_focus() {
        let dir = std::env::temp_dir().join(format!("scmfd-focus-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        util::write_json(&dir.join("config.json"), &json!({"focus": "combat"})).unwrap();
        let st = Store::new(&dir);
        st.set_up().unwrap();
        let names: Vec<Json> = st.ids().iter().map(|pid| st.load(pid).0.unwrap()["name"].clone()).collect();
        assert_eq!(names, vec![json!("FIGHT"), json!("FLY"), json!("SHIP")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_and_names() {
        assert_eq!(button_id("18"), None);
        assert_eq!(button_id("i16").as_deref(), Some("i16"));
        assert_eq!(place("i6"), "Black button 7/8");
        assert_eq!(pretty("ralt+l"), "Right Alt + L");
        assert_eq!(made("ship 2026-12-01 18-00-00 3.json"), ("2026-12-01 18-00-00".into(), 3));
        assert_eq!(made("deleted panel-2 2026-12-01 18-00-00.json"), ("2026-12-01 18-00-00".into(), 1));
        assert_eq!(kept_deleted("deleted panel-2 2026-12-01 18-00-00 2.json").unwrap().1, "2026-12-01 18:00:00");
    }

    #[test]
    fn store_round_trip() {
        let dir = std::env::temp_dir().join(format!("scmfd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir);
        st.set_up().unwrap();
        assert_eq!(st.ids(), vec!["ship", "panel-2", "panel-3"]);
        let p = st.load("ship").0.unwrap();
        st.save(&p, "ship").unwrap();
        assert_eq!(st.versions("ship").len(), 1);
        let id = st.add(&blank("X", &p)).unwrap();
        assert_eq!(id, "panel-4");
        let kept = st.delete(&id).unwrap();
        assert_eq!(st.deleted(10).len(), 1);
        assert_eq!(st.restore(&kept).unwrap(), "panel-4");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
