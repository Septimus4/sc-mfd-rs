//! How the HIT and missile alerts look around the edge of the screen. You choose one style for each, in the editor's
//! Settings tab.
//!
//! They're made to be told apart out of the corner of your eye: HIT is sudden and stays where it is, and a missile
//! warning keeps going, and (in most styles) moves. A missile warning always wins: while one is up, hits don't show.
//!
//! This file only works out what to draw. A look is (how bright the whole border is from 0 to 1, parts): each part is
//! (start, end, brightness) along the border, as fractions of the way round, clockwise from the top left corner.
use crate::util::Json;
use serde_json::json;
use std::f64::consts::PI;

pub const HIT: [(&str, &str); 4] = [
    ("strike", "Strike: one hard flash that dies away"),
    ("blink", "Blink: the whole border blinks"),
    ("double", "Double tap: two sharp flashes, then quiet"),
    ("corners", "Corners: only the corners flash, then glow"),
];
pub const MISSILE: [(&str, &str); 4] = [
    ("spin", "Spin: two segments circle a dim border"),
    ("fade", "Fade: the whole border breathes in and out"),
    ("crawl", "Crawl: dashes move slowly around the border"),
    ("closing", "Closing in: bars close in on the middle of each side"),
];

pub fn styles(kind: &str) -> &'static [(&'static str, &'static str)] {
    if kind == "hit" {
        &HIT
    } else {
        &MISSILE
    }
}

pub fn is_style(kind: &str, s: &str) -> bool {
    styles(kind).iter().any(|(k, _)| *k == s)
}

pub const PULSE_S: f64 = 0.9;
pub fn hit_lasts(style: &str) -> f64 {
    match style {
        "strike" => 0.7,
        "double" => 0.32,
        "corners" => 1.0,
        _ => 0.0,
    }
}
const STRIKE_STEPS: f64 = 6.0;
const TAPS: [(f64, f64); 2] = [(0.0, 0.12), (0.2, 0.32)];
const CORNER_GLOW: f64 = 0.35;
const CORNER: f64 = 0.05;
const SPIN_S: f64 = 1.8;
const SPIN_PIECE: f64 = 0.08;
const SPIN_BASE: f64 = 0.28;
const SPIN_TAIL: [(f64, f64); 4] = [(0.4, 3.0), (0.55, 2.0), (0.75, 1.0), (1.0, 0.0)];
const CRAWL_DASHES: usize = 36;
const CRAWL_S: f64 = 0.85;
const CRAWL_LEVEL: f64 = 0.9;
const CLOSING_S: f64 = 1.1;
const CLOSING_BAR: f64 = 0.035;
const CLOSING_MEET: f64 = 0.85;

#[derive(Clone, Debug, PartialEq)]
pub struct Styles {
    pub hit: String,
    pub missile: String,
}

/// {"hit": style, "missile": style} from config.json: anything that isn't a style is the usual one.
pub fn clean(v: &Json) -> Styles {
    let pick = |kind: &str, default: &str| {
        v.get(kind).and_then(|s| s.as_str()).filter(|s| is_style(kind, s)).unwrap_or(default).to_string()
    };
    Styles { hit: pick("hit", "strike"), missile: pick("missile", "spin") }
}

impl Styles {
    pub fn to_json(&self) -> Json {
        json!({"hit": self.hit, "missile": self.missile})
    }
}

fn tapping(since: f64) -> bool {
    TAPS.iter().any(|(a, b)| *a <= since && since < *b)
}

fn pymod(a: f64, b: f64) -> f64 {
    a - b * (a / b).floor()
}

/// How bright HIT is, from 0 to 1. since: seconds since this pulse began. t: the time now.
pub fn hit_level(style: &str, since: f64, t: f64) -> f64 {
    if style == "blink" {
        return if pymod(t * 4.0, 1.0) < 0.6 { 1.0 } else { 0.0 };
    }
    if since < 0.0 {
        return 0.0;
    }
    match style {
        "strike" => {
            if since < hit_lasts("strike") {
                1.0 - (since / hit_lasts("strike") * STRIKE_STEPS).floor() / STRIKE_STEPS
            } else {
                0.0
            }
        }
        "double" => {
            if tapping(since) {
                1.0
            } else {
                0.0
            }
        }
        _ => {
            if tapping(since) {
                1.0
            } else if since < hit_lasts("corners") {
                CORNER_GLOW
            } else {
                0.0
            }
        }
    }
}

pub type Parts = Vec<(f64, f64, f64)>;

pub fn hit_look(style: &str, since: f64, t: f64) -> (f64, Parts) {
    let level = hit_level(style, since, t);
    if style != "corners" {
        return (level, vec![]);
    }
    (
        0.0,
        if level > 0.0 {
            [0.0, 0.25, 0.5, 0.75].iter().map(|c| (c - CORNER, c + CORNER, level)).collect()
        } else {
            vec![]
        },
    )
}

/// How bright the button lights are during a missile warning, from 0.35 to 1.
pub fn missile_light(t: f64) -> f64 {
    0.35 + 0.65 * (0.5 + 0.5 * (t * 2.0 * PI * 1.2).sin())
}

pub fn missile_look(style: &str, t: f64) -> (f64, Parts) {
    match style {
        "fade" => (missile_light(t), vec![]),
        "spin" => {
            let front = pymod(t / SPIN_S, 1.0);
            let mut parts = vec![];
            for (level, behind) in SPIN_TAIL {
                let start = front - behind * SPIN_PIECE * 0.9;
                parts.push((start, start + SPIN_PIECE, level));
                parts.push((start + 0.5, start + 0.5 + SPIN_PIECE, level));
            }
            (SPIN_BASE, parts)
        }
        "crawl" => {
            let each = 1.0 / CRAWL_DASHES as f64;
            let moved = pymod(t / CRAWL_S, 1.0) * each;
            (
                0.0,
                (0..CRAWL_DASHES)
                    .map(|n| (n as f64 * each + moved, n as f64 * each + moved + each / 2.0, CRAWL_LEVEL))
                    .collect(),
            )
        }
        _ => {
            let now = pymod(t / CLOSING_S, 1.0);
            let gone = (0.125 - CLOSING_BAR) * (now / CLOSING_MEET).min(1.0);
            let level = if now > CLOSING_MEET { 1.0 } else { 0.85 };
            let mut parts = vec![];
            for side in 0..4 {
                let s = side as f64;
                parts.push((s / 4.0 + gone, s / 4.0 + gone + CLOSING_BAR, level));
                parts.push(((s + 1.0) / 4.0 - gone - CLOSING_BAR, (s + 1.0) / 4.0 - gone, level));
            }
            (SPIN_BASE, parts)
        }
    }
}

/// A part of the border as straight pieces: [(side, from, to), ...]. side: 0 top (left to right), 1 right (down),
/// 2 bottom (right to left), 3 left (up). from and to: 0 to 1 along that side.
pub fn pieces(start: f64, end: f64) -> Vec<(usize, f64, f64)> {
    let length = (end - start).min(1.0);
    if length <= 1e-9 {
        return vec![];
    }
    let mut at = pymod(start, 1.0);
    let stop = at + length;
    let mut out = vec![];
    while stop - at > 1e-9 {
        let side = (at * 4.0 + 1e-9).floor();
        let upto = stop.min((side + 1.0) / 4.0);
        out.push(((side as i64).rem_euclid(4) as usize, (at * 4.0 - side).max(0.0), (upto * 4.0 - side).min(1.0)));
        at = upto;
    }
    out
}
