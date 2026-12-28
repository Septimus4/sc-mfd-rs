//! Where widgets go in the middle of the screen. This file only works out positions; widgets.rs does the drawing.
//! There are three areas, and widgets stack from top to bottom in each one. A panel whose widgets don't fit is
//! refused. All sizes are fractions of the visible square.
use crate::util::{Json, Obj};
use serde_json::{json, Value};

pub struct Area {
    pub name: &'static str,
    pub title: &'static str,
    pub start: f64,
    pub end: f64,
    pub width: f64,
}

pub struct Kind {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub group: &'static str,
    pub height: f64,
    pub width: f64,
    pub space: f64,
    pub areas: &'static [&'static str],
    pub most: usize,
    pub fills: bool,
}

pub const AREAS: [Area; 3] = [
    Area { name: "top", title: "Top", start: 0.0810, end: 0.2456, width: 0.74 },
    Area { name: "middle", title: "Middle", start: 0.26 + 12.0 / 768.0, end: 0.645, width: 0.75 },
    Area { name: "bottom", title: "Bottom", start: 0.6600, end: 0.8300, width: 0.72 },
];
pub const AREA_NAMES: [&str; 3] = ["top", "middle", "bottom"];

pub fn area(name: &str) -> &'static Area {
    AREAS.iter().find(|a| a.name == name).unwrap_or(&AREAS[0])
}

const ALL: &[&str] = &["top", "middle", "bottom"];

macro_rules! kind {
    ($n:expr, $t:expr, $a:expr, $g:expr, $h:expr, $w:expr) => {
        Kind {
            name: $n,
            title: $t,
            about: $a,
            group: $g,
            height: $h,
            width: $w,
            space: 0.012,
            areas: ALL,
            most: 1,
            fills: false,
        }
    };
    ($n:expr, $t:expr, $a:expr, $g:expr, $h:expr, $w:expr, space $s:expr) => {
        Kind {
            name: $n,
            title: $t,
            about: $a,
            group: $g,
            height: $h,
            width: $w,
            space: $s,
            areas: ALL,
            most: 1,
            fills: false,
        }
    };
}

pub const KINDS: [Kind; 26] = [
    kind!("ship", "Ship name", "The ship you're flying", "Ship", 0.044, 0.50),
    Kind {
        name: "warnings",
        title: "Warnings",
        about: "Cautions, systems that are off, and changed flight assists",
        group: "Ship",
        height: 0.110,
        width: 0.70,
        space: 0.012,
        areas: &["middle"],
        most: 1,
        fills: true,
    },
    kind!("cautions", "Caution lights", "All ten caution lights", "Ship", 0.110, 0.62),
    kind!("power", "Power", "Which systems have power", "Ship", 0.100, 0.62),
    kind!("modes", "Flight modes", "Coupled, ESP, G-safe, speed limiter and proximity assist", "Ship", 0.050, 0.62),
    kind!("flight", "Flight data", "Speed, vertical speed and G", "Ship", 0.042, 0.58),
    kind!("heading", "Heading", "Your heading on a moving scale", "Ship", 0.096, 0.56),
    kind!("fuel", "Hydrogen", "Hydrogen fuel", "Ship", 0.046, 0.60),
    kind!("boost", "Boost", "Boost left", "Ship", 0.046, 0.60),
    kind!("quantum", "Quantum", "Quantum fuel, the quantum drive's light, and JUMP during travel", "Ship", 0.090, 0.60),
    kind!("landing", "Landing", "Gear, VTOL and LANDED, then radar altitude and vertical speed", "Ship", 0.090, 0.62),
    kind!(
        "mode",
        "Master mode",
        "NAV, SCM or stealth, and what your seat is set to (mining, scanning...)",
        "Ship",
        0.050,
        0.62
    ),
    kind!(
        "jump",
        "Quantum jump",
        "Spooling and calibration, then where you're going, how far it is and how long it takes",
        "Ship",
        0.112,
        0.66
    ),
    kind!("shields", "Shields and hull", "Each shield face around the ship, and the hull", "Combat", 0.168, 0.70),
    kind!(
        "weapons",
        "Weapons",
        "The fire preset, how many weapons are ready, gimbals and staggered fire",
        "Combat",
        0.090,
        0.66
    ),
    kind!(
        "countermeasures",
        "Countermeasures",
        "Decoys and noise left: amber when few, red when none",
        "Combat",
        0.046,
        0.62
    ),
    kind!("where", "Where you are", "The place you're at, and its planet or system", "Place", 0.042, 0.68),
    kind!("place", "Location", "Who's in charge here, your CrimeStat, and LANDED", "Place", 0.042, 0.60, space 0.004),
    kind!("status", "Zone and air", "Armistice, monitored space, air and temperature", "Place", 0.050, 0.68, space 0.0146),
    kind!("vitals", "Health and oxygen", "Works on foot too", "You", 0.092, 0.60),
    kind!(
        "body",
        "Food and water",
        "Hydration, nutrition, heart rate, body temperature and radiation",
        "You",
        0.138,
        0.62
    ),
    kind!(
        "contract",
        "Contract",
        "The contract you're tracking: what to do next, how far along it is, and the time left",
        "You",
        0.124,
        0.70
    ),
    kind!(
        "hangar",
        "Exec hangar",
        "Whether it's open, its countdown, and when it opens and closes",
        "Timers",
        0.080,
        0.60
    ),
    kind!("server", "Server", "Your server's region, and how long you've been on it", "Timers", 0.034, 0.335, space 0.020),
    kind!("stopwatch", "Stopwatch", "Needs a stopwatch button to start and stop it", "Timers", 0.054, 0.26),
    Kind {
        name: "note",
        title: "Note",
        about: "Your own words",
        group: "Timers",
        height: 0.042,
        width: 0.0,
        space: 0.012,
        areas: ALL,
        most: 3,
        fills: false,
    },
];

pub fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name == name)
}

pub const SIZES: [(&str, f64); 3] = [("small", 0.85), ("normal", 1.0), ("large", 1.2)];
pub const STATUS_PARTS: [(&str, &str); 4] =
    [("armistice", "Armistice"), ("monitored", "Monitored"), ("air", "Air"), ("temperature", "Temperature")];
pub const FLIGHT_PARTS: [(&str, &str); 3] = [("speed", "Speed"), ("vsi", "Vertical speed"), ("g", "G")];
pub const VITALS_PARTS: [(&str, &str); 2] = [("health", "Health"), ("oxygen", "Oxygen")];
pub const SERVER_SHOWS: [(&str, &str); 3] =
    [("both", "Region and time"), ("region", "Region only"), ("time", "Time only")];
pub const HANGAR_TIMES: [(&str, &str); 3] = [
    ("window", "The next window: when it opens and closes"),
    ("next", "Only when it next opens or closes"),
    ("none", "No clock times"),
];
pub const NOTE_COLORS: [(&str, &str); 3] = [("fg", "Main"), ("info", "Softer"), ("dim", "Dim")];
pub const ASSISTS: [(&str, &str); 3] = [("ESP", "ESP"), ("GSAFE", "G-safe"), ("LIMIT", "Speed limiter")];
pub const NOTE_LINES: usize = 2;
pub const NOTE_LETTERS: usize = 26;
pub const NOTE_LETTER: f64 = 13.0 / 756.0;
pub const MAX_MINUTES: i64 = 180;

pub fn parts(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match name {
        "status" => Some(&STATUS_PARTS),
        "flight" => Some(&FLIGHT_PARTS),
        "vitals" => Some(&VITALS_PARTS),
        _ => None,
    }
}

fn part_widths(name: &str) -> Option<(&'static [(&'static str, f64)], f64)> {
    match name {
        "status" => {
            Some((&[("armistice", 0.178), ("monitored", 0.178), ("air", 0.178), ("temperature", 0.102)], 0.011))
        }
        "flight" => Some((&[("speed", 0.172), ("vsi", 0.188), ("g", 0.140)], 0.038)),
        _ => None,
    }
}

pub fn default() -> Json {
    json!({"top": [{"type": "ship"}, {"type": "place"}, {"type": "status"}],
           "middle": [{"type": "warnings"}],
           "bottom": [{"type": "hangar"}, {"type": "server"}]})
}

fn ty(item: &Json) -> &str {
    item.get("type").and_then(|v| v.as_str()).unwrap_or("")
}

/// The parts a widget shows, always in the usual order.
pub fn parts_of(item: &Json) -> Vec<&'static str> {
    let every = parts(ty(item)).unwrap_or(&[]);
    let chosen = item.get("show").and_then(|v| v.as_array());
    every
        .iter()
        .map(|(p, _)| *p)
        .filter(|p| chosen.map(|c| c.iter().any(|x| x.as_str() == Some(p))).unwrap_or(true))
        .collect()
}

/// (height, width) of a widget.
pub fn size_of(item: &Json) -> (f64, f64) {
    let name = ty(item);
    let Some(k) = kind(name) else { return (0.0, 0.0) };
    let (mut height, mut width) = (k.height, k.width);
    if name == "note" {
        let text = item.get("text").and_then(|v| v.as_str()).unwrap_or("");
        let lines: Vec<&str> = text.split('\n').collect();
        height += 0.034 * (lines.len() as f64 - 1.0);
        let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        width = f64::max(0.10, longest as f64 * NOTE_LETTER + 0.02);
    } else if name == "hangar"
        && !item.get("lights").and_then(|v| v.as_bool()).unwrap_or(true)
        && item.get("times").and_then(|v| v.as_str()).unwrap_or("window") == "none"
    {
        height = 0.046;
    } else if name == "vitals" {
        height = 0.046 * parts_of(item).len() as f64;
    } else if let Some((widths, gap)) = part_widths(name) {
        let shown = parts_of(item);
        width = shown.iter().map(|p| widths.iter().find(|(n, _)| n == p).map(|(_, w)| *w).unwrap_or(0.0)).sum::<f64>()
            + gap * (shown.len() as f64 - 1.0)
            + 0.006;
    }
    let size = item.get("size").and_then(|v| v.as_str()).unwrap_or("normal");
    let k = SIZES.iter().find(|(n, _)| *n == size).map(|(_, k)| *k).unwrap_or(1.0);
    (height * k, width * k)
}

/// Each widget's (top, bottom) in this area, or an error if they don't fit.
pub fn arrange(name: &str, items: &[Json]) -> Result<Vec<(f64, f64)>, String> {
    let a = area(name);
    let room = a.end - a.start;
    let sizes: Vec<(f64, f64)> = items.iter().map(size_of).collect();
    for (item, (_, width)) in items.iter().zip(&sizes) {
        if *width > a.width + 1e-9 {
            return Err(format!(
                "{} is too wide for the {}. Try a smaller size",
                kind(ty(item)).map(|k| k.title).unwrap_or("?"),
                a.title.to_lowercase()
            ));
        }
    }
    let spaces: Vec<f64> = items
        .iter()
        .enumerate()
        .map(|(i, it)| if i == 0 { 0.0 } else { kind(ty(it)).map(|k| k.space).unwrap_or(0.0) })
        .collect();
    let needed: f64 = sizes.iter().map(|(h, _)| h).sum();
    let gaps: f64 = spaces.iter().sum();
    if needed > room + 1e-9 {
        return Err(format!("There isn't enough room in the {} area", a.title.to_lowercase()));
    }
    let fills = |it: &Json| kind(ty(it)).map(|k| k.fills).unwrap_or(false);
    let extra = if items.iter().any(fills) { f64::max(0.0, room - needed - gaps) } else { 0.0 };
    let shrink = if gaps != 0.0 { f64::min(1.0, (room - needed) / gaps) } else { 1.0 };
    let total = needed + gaps * shrink + extra;
    let mut out = Vec::new();
    let mut y = a.start + f64::max(0.0, room - total) / 2.0;
    for (k, (item, (height, _))) in items.iter().zip(&sizes).enumerate() {
        y += spaces[k] * shrink;
        let bottom = y + height + if fills(item) { extra } else { 0.0 };
        out.push((y, f64::min(bottom, a.end)));
        y = bottom;
    }
    Ok(out)
}

pub fn area_items(widgets: &Json, area: &str) -> Vec<Json> {
    widgets.get(area).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}

/// [(area, index, widget, top, bottom), ...] for every widget.
pub fn arrange_all(widgets: &Json) -> Result<Vec<(&'static str, usize, Json, f64, f64)>, String> {
    let mut out = Vec::new();
    for a in AREA_NAMES {
        let items = area_items(widgets, a);
        let spots = arrange(a, &items)?;
        for (i, (item, (top, bottom))) in items.into_iter().zip(spots).enumerate() {
            out.push((a, i, item, top, bottom));
        }
    }
    Ok(out)
}

fn is_printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{200b}'..='\u{200f}' | '\u{feff}')
}

/// Tidy text: single spaces on each line, no blank lines at the ends, in capitals.
pub fn tidy_lines(value: &str) -> String {
    let lines: Vec<String> = value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines.join("\n").trim_matches('\n').to_uppercase()
}

pub fn printable(text: &str) -> bool {
    text.chars().all(|c| is_printable(c) || c == '\n')
}

fn note_text(value: &Json) -> Result<String, String> {
    let Some(v) = value.as_str() else { return Err("A note must be text".into()) };
    let text = tidy_lines(v);
    if text.matches('\n').count() >= NOTE_LINES {
        return Err(format!("A note can have {NOTE_LINES} lines at most"));
    }
    if text.split('\n').any(|l| l.chars().count() > NOTE_LETTERS) {
        return Err(format!("A note can have {NOTE_LETTERS} letters on each line at most"));
    }
    if !printable(&text) {
        return Err("The note has a character that can't be shown".into());
    }
    Ok(text)
}

/// A widget with only known settings, or an error.
pub fn clean_widget(item: &Json) -> Result<Json, String> {
    let name = item.get("type").and_then(|v| v.as_str()).filter(|n| kind(n).is_some());
    let (Some(name), true) = (name, item.is_object()) else { return Err("That isn't a widget".into()) };
    let k = kind(name).unwrap();
    let mut out = Obj::new();
    out.insert("type".into(), json!(name));
    let size = item.get("size").cloned().unwrap_or(json!("normal"));
    let size = size.as_str().filter(|s| SIZES.iter().any(|(n, _)| n == s)).ok_or("That isn't a widget size")?;
    if size != "normal" && !k.fills {
        out.insert("size".into(), json!(size));
    }
    let show = item.get("show").filter(|v| !v.is_null());
    if let (Some(ps), Some(show)) = (parts(name), show) {
        let list = show.as_array().filter(|l| {
            !l.is_empty() && l.iter().all(|p| p.as_str().map(|p| ps.iter().any(|(n, _)| *n == p)).unwrap_or(false))
        });
        let Some(list) = list else { return Err(format!("{} needs at least one thing to show", k.title)) };
        let chosen: Vec<&str> =
            ps.iter().map(|(n, _)| *n).filter(|n| list.iter().any(|x| x.as_str() == Some(n))).collect();
        if chosen.len() != ps.len() {
            out.insert("show".into(), json!(chosen));
        }
    }
    if name == "server" {
        if let Some(show) = show {
            let s = show
                .as_str()
                .filter(|s| SERVER_SHOWS.iter().any(|(n, _)| n == s))
                .ok_or("That isn't something the server widget can show")?;
            if s != "both" {
                out.insert("show".into(), json!(s));
            }
        }
    }
    if name == "hangar" {
        let lights = item.get("lights").cloned().unwrap_or(json!(true));
        let lights = lights.as_bool().ok_or("The hangar's lights must be on or off")?;
        if !lights {
            out.insert("lights".into(), json!(false));
        }
        let times = item.get("times").cloned().unwrap_or(json!("window"));
        let times = times
            .as_str()
            .filter(|s| HANGAR_TIMES.iter().any(|(n, _)| n == s))
            .ok_or("That isn't something the hangar widget can show")?;
        if times != "window" {
            out.insert("times".into(), json!(times));
        }
        if let Some(m) = item.get("minutes").filter(|v| !v.is_null()) {
            match m.as_i64() {
                Some(x) if m.is_i64() && (0..=MAX_MINUTES).contains(&x) => {
                    out.insert("minutes".into(), json!(x));
                }
                _ => return Err(format!("The hangar's amber time must be from 0 to {MAX_MINUTES} minutes")),
            }
        }
    }
    if name == "warnings" {
        if let Some(a) = item.get("assists").filter(|v| !v.is_null()) {
            let o = a
                .as_object()
                .filter(|o| o.iter().all(|(k, v)| ASSISTS.iter().any(|(n, _)| n == k) && v.is_boolean()))
                .ok_or("The flight assists must each be on or off")?;
            let mut m = Obj::new();
            for (n, _) in ASSISTS {
                if let Some(v) = o.get(n) {
                    m.insert(n.into(), v.clone());
                }
            }
            out.insert("assists".into(), Value::Object(m));
        }
        if let Some(d) = item.get("doors").filter(|v| !v.is_null()) {
            let d = d.as_bool().ok_or("The door warnings must be on or off")?;
            if !d {
                out.insert("doors".into(), json!(false));
            }
        }
    }
    if name == "note" {
        out.insert("text".into(), json!(note_text(item.get("text").unwrap_or(&json!("")))?));
        let color = item.get("color").cloned().unwrap_or(json!("info"));
        let c = color
            .as_str()
            .filter(|s| NOTE_COLORS.iter().any(|(n, _)| n == s))
            .ok_or("That isn't a color for a note")?;
        if c != "info" {
            out.insert("color".into(), json!(c));
        }
    }
    Ok(Value::Object(out))
}

/// A panel's widgets with only known settings, or an error if something's wrong or they don't fit.
pub fn clean(data: &Json) -> Result<Json, String> {
    let Some(d) = data.as_object() else { return Err("The widgets aren't right".into()) };
    if !AREA_NAMES.iter().all(|a| d.get(*a).map(|v| v.is_array()).unwrap_or(true)) {
        return Err("The widgets aren't right".into());
    }
    let mut out = Obj::new();
    let mut every: Vec<String> = Vec::new();
    for a in AREA_NAMES {
        let items = d.get(a).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if items.len() > 12 {
            return Err("There are too many widgets".into());
        }
        let mut cleaned = Vec::new();
        for it in &items {
            let c = clean_widget(it)?;
            let k = kind(ty(&c)).unwrap();
            if !k.areas.contains(&a) {
                return Err(format!("{} can only go in the middle", k.title));
            }
            every.push(ty(&c).to_string());
            cleaned.push(c);
        }
        out.insert(a.into(), Value::Array(cleaned));
    }
    for k in &KINDS {
        if every.iter().filter(|t| *t == k.name).count() > k.most {
            return Err(if k.most == 1 {
                format!("A panel can have one {}", k.title)
            } else {
                format!("A panel can have {} of {} at most", k.most, k.title)
            });
        }
    }
    let out = Value::Object(out);
    arrange_all(&out)?;
    Ok(out)
}

/// A new widget with its usual settings.
pub fn new(name: &str) -> Json {
    if name == "note" {
        json!({"type": name, "text": "YOUR NOTE"})
    } else {
        json!({"type": name})
    }
}

/// Widget type -> the areas where another one would fit, at the end.
pub fn where_fits(widgets: &Json) -> Json {
    let mut out = Obj::new();
    for k in &KINDS {
        let mut fits = Vec::new();
        let count =
            AREA_NAMES.iter().map(|a| area_items(widgets, a).iter().filter(|i| ty(i) == k.name).count()).sum::<usize>();
        if count < k.most {
            for a in k.areas {
                let mut items = area_items(widgets, a);
                items.push(new(k.name));
                if arrange(a, &items).is_ok() {
                    fits.push(json!(a));
                }
            }
        }
        out.insert(k.name.into(), Value::Array(fits));
    }
    Value::Object(out)
}

/// Area -> how much of it is used, from 0 to 1.
pub fn room(widgets: &Json) -> Json {
    let mut out = Obj::new();
    for a in &AREAS {
        let used: f64 = area_items(widgets, a.name).iter().map(|i| size_of(i).0).sum();
        out.insert(a.name.into(), crate::util::jnum(f64::min(1.0, used / (a.end - a.start))));
    }
    Value::Object(out)
}
