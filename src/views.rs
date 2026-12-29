//! The FLY, SHIP and FIGHT views: whole pages that change with the moment (see story.rs), with icons on the buttons, the
//! same four things in the corners, and a line at the bottom that says what happened, why, and what to press.
//! Positions are those of the design, on a 768 square; V turns them into pixels.
use crate::canvas::{Rect, Rgb, Surface};
use crate::core::Core;
use crate::effects;
use crate::hangar::{self, HState};
use crate::ink::{self, Edge};
use crate::pages::ShipPage;
use crate::render::{inner_edge_point, osb_edge_point, rnd, BASE};
use crate::story::{self, Level, Moment};
use crate::styles::shade;
use crate::telemetry::ShipData;
use crate::util;
use crate::widgets::{distance, duration};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Fly,
    Ship,
    Fight,
}

/// (a panel's "view", its name, what the editor says about it)
pub const VIEWS: [(&str, View, &str); 3] = [
    ("fly", View::Fly, "FLY: flying"),
    ("ship", View::Ship, "SHIP: the ship"),
    ("fight", View::Fight, "FIGHT: fighting"),
];

pub fn view(name: &str) -> Option<View> {
    VIEWS.iter().find(|v| v.0 == name).map(|v| v.1)
}

/// The pages of a view, in the order SYM goes through them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leaf {
    Height,
    Flight,
    Jump,
    Place,
    Systems,
    Start,
    Body,
    Guns,
    Hangar,
}

impl View {
    pub fn leaves(self) -> &'static [Leaf] {
        match self {
            View::Fly => &[Leaf::Height, Leaf::Flight, Leaf::Jump, Leaf::Place],
            View::Ship => &[Leaf::Systems, Leaf::Start, Leaf::Body],
            View::Fight => &[Leaf::Guns, Leaf::Hangar],
        }
    }

    /// Which events are for it (story.rs).
    pub fn who(self) -> u8 {
        match self {
            View::Fly => story::FLY,
            View::Ship => story::SHIP,
            View::Fight => story::FIGHT,
        }
    }

    /// The page for this moment.
    pub fn leaf_now(self, c: &Core) -> Leaf {
        let (d, m) = (c.tel(), c.story.moment);
        match (self, m) {
            (View::Fly, Moment::Foot) => Leaf::Place,
            (View::Fly, Moment::Jump | Moment::Travel) => Leaf::Jump,
            (View::Fly, Moment::Parked | Moment::TakeOff | Moment::Landing) => Leaf::Height,
            (View::Fly, _) => Leaf::Flight,
            (View::Ship, Moment::Foot) => Leaf::Body,
            (View::Ship, Moment::Parked) if d.state_of("engines") == Some(false) => Leaf::Start,
            (View::Ship, _) => Leaf::Systems,
            (View::Fight, Moment::Foot | Moment::Parked) if !c.story.attacked(c.t) => Leaf::Hangar,
            (View::Fight, _) => Leaf::Guns,
        }
    }
}

/// How a button looks, and so what it's telling you.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// a key you can press
    Ready,
    Off,
    On,
    /// how far, if the game says
    Moving(Option<f64>),
    /// sent, and the ship hasn't answered yet
    Sent,
    /// press this one now
    Next,
    Warn,
    /// press again, and it can't be undone
    Danger,
    /// it does nothing where you are
    Nothing,
}

pub struct Button {
    /// "4", or "i4" for one between two
    pub id: String,
    pub icon: Option<&'static str>,
    pub caption: String,
    pub look: Look,
}

/// The icon of each action (a preset's id).
pub fn icon_of(preset: &str) -> Option<&'static str> {
    Some(match preset {
        "weapons_up" | "thrusters_up" | "shields_up" => "plus",
        "weapons_down" | "thrusters_down" | "shields_down" => "minus",
        "weapons" => "wpn",
        "thrusters" => "thr",
        "shields" => "shield",
        "flight_ready" => "ready",
        "power_all" => "power",
        "gear" => "gear",
        "vtol" => "vtol",
        "transform" => "xfrm",
        "dock" => "dock",
        "atc" => "atc",
        "quantum" => "qt",
        "stagger" => "stagger",
        "nav_mode" => "nav",
        "gimbals" => "gimbal",
        "decoy" => "decoy",
        "noise" => "noise",
        "turrets" | "turret_1" | "turret_2" | "turret_3" => "turret",
        "eject" => "eject",
        "headlights" => "lights",
        "light_amp" => "eye",
        "doors" => "doors",
        "port_lock" => "lock",
        "accept" => "accept",
        "stopwatch" => "timer",
        "repair" => "repair",
        "open_panel" => "menu",
        _ => return None,
    })
}

const TILE: (f64, f64) = (78.0, 86.0);
const SMALL: (f64, f64) = (74.0, 58.0);
const SYSTEMS: [(&str, &str, &str); 9] = [
    ("PWR", "power", "power plant"),
    ("THR", "thr", "engines"),
    ("WPN", "wpn", "guns"),
    ("SHLD", "shield", "shields"),
    ("COOL", "cool", "coolers"),
    ("RADR", "radar", "radar"),
    ("LIFE", "air", "life support"),
    ("GRAV", "grav", "gravity"),
    ("EMIT", "emit", "shield emitters"),
];

const BLACK: Rgb = (0, 0, 0);
/// about how much brighter the glow makes a part, thin or filled
const GLOW_ADDS: f64 = 0.22;
/// inside the ship's outline
const HULL_FILL: Rgb = (10, 15, 20);

/// The bottom line: what happened, why, and what to do about it.
struct Line {
    level: Level,
    icon: &'static str,
    title: String,
    why: String,
    /// (what to press, its icon)
    press: Option<(&'static str, &'static str)>,
    age: String,
}

impl Line {
    fn new(level: Level, icon: &'static str, title: impl Into<String>, why: impl Into<String>) -> Self {
        Line { level, icon, title: title.into(), why: why.into(), press: None, age: String::new() }
    }

    fn press(mut self, what: &'static str, icon: &'static str) -> Self {
        self.press = Some((what, icon));
        self
    }
}

/// How long ago, in steps, so it doesn't change all the time.
fn ago(s: f64) -> String {
    match s as i64 {
        ..=4 => "now".into(),
        s @ 5..=59 => format!("{} s ago", s / 5 * 5),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

fn whole(v: Option<f64>) -> String {
    // the font has no minus sign, and its hyphen is too short for one
    v.filter(|v| v.is_finite()).map(|v| format!("{:.0}", v + 0.0).replace('-', "–")).unwrap_or("--".into())
}

fn percent(v: Option<f64>) -> String {
    v.map(|v| format!("{:.0}%", v * 100.0)).unwrap_or("--".into())
}

/// "31.4 GM" -> ("31.4", "Gm")
fn far(km: f64) -> (String, String) {
    let text = distance(km * 1000.0);
    let (v, unit) = text.split_once(' ').unwrap_or((&text, ""));
    let unit = match unit {
        "KM" => "km",
        "MM" => "Mm",
        "GM" => "Gm",
        _ => "m",
    };
    (v.into(), unit.into())
}

fn nav(d: &ShipData) -> bool {
    d.master_mode.map(|m| m.0 == "NAV").unwrap_or(d.nav)
}

fn flying(d: &ShipData) -> bool {
    d.ship.is_some() && d.landed == Some(false)
}

/// The engines went off in flight. (In a jump the game flies the ship.)
pub fn engines_lost(d: &ShipData) -> bool {
    flying(d) && !d.quantum && d.state_of("engines") == Some(false)
}

fn sinking(d: &ShipData) -> bool {
    flying(d) && d.vsi.is_some_and(|v| v <= -10.0) && d.radar_alt.is_some_and(|a| a < 300.0) && story::gear_down(d)
}

/// How one of the ship's systems is.
#[derive(Clone, Copy, PartialEq)]
enum State {
    On,
    Off,
    Fault,
    Bad,
}

fn system(d: &ShipData, name: &str) -> State {
    let light = d.annun.get(name).map(|s| s.as_str()).unwrap_or("");
    if light.starts_with("MAJOR") || (name == "THR" && engines_lost(d)) {
        State::Bad
    } else if light.starts_with("MINOR") {
        State::Fault
    } else if d.power.get(name) == Some(&true) {
        State::On
    } else {
        State::Off
    }
}

/// What's broken, in words, or None.
fn damage(d: &ShipData) -> Option<String> {
    d.ship.as_ref()?;
    if d.hull.is_some_and(|h| h < story::HULL_LOW) {
        return Some("hull under 50%".into());
    }
    if engines_lost(d) {
        return Some("the engines are off".into());
    }
    SYSTEMS.iter().find(|s| system(d, s.0) == State::Bad).map(|s| format!("{} failed", s.2))
}

/// The hangar timer (the editor's preview makes its own up).
fn hangar_now(c: &Core) -> Option<HState> {
    c.hangar_fake.clone().or_else(|| c.hangar.as_ref().map(|h| h.state(util::now())))
}

struct V<'a> {
    c: &'a Core,
    s: &'a mut Surface,
    /// pixels per unit of the design
    k: f64,
    white: Rgb,
    /// labels
    grey: Rgb,
    /// what's off
    off: Rgb,
    /// tracks and rules
    faint: Rgb,
    accent: Rgb,
    lit: Rgb,
    warn: Rgb,
    warn_fill: Rgb,
    red: Rgb,
}

impl<'a> V<'a> {
    fn new(c: &'a Core, s: &'a mut Surface) -> Self {
        let p = &c.paint;
        // the glow adds light to a color, which would turn amber into yellow and red into pink
        let less = |name: &str| shade(p.color(name), 1.0 / (1.0 + GLOW_ADDS * c.glow));
        let (off, accent, warn) = (p.color("dim"), less("accent"), less("warn"));
        V {
            c,
            k: s.w as f64 / BASE,
            s,
            white: p.color("fg"),
            grey: p.color("info"),
            off,
            faint: shade(off, 0.43),
            accent,
            lit: shade(accent, 0.2),
            warn,
            warn_fill: shade(warn, 0.2),
            red: less("alert"),
        }
    }

    fn d(&self) -> &'a ShipData {
        self.c.tel()
    }

    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        (x * self.k, y * self.k)
    }

    fn fill(&mut self, x: f64, y: f64, w: f64, h: f64, col: Rgb) {
        let r = self.rect(x, y, w, h);
        self.s.fill(col, r);
    }

    fn rect(&self, x: f64, y: f64, w: f64, h: f64) -> Rect {
        let (l, t) = (rnd(x * self.k), rnd(y * self.k));
        Rect::new(l, t, (rnd((x + w) * self.k) - l).max(1), (rnd((y + h) * self.k) - t).max(1))
    }

    /// A tile with an edge, or without for no line.
    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, x: f64, y: f64, w: f64, h: f64, r: f64, inside: Option<Rgb>, edge: Option<(Rgb, f64)>) {
        let (a, k) = (self.rect(x, y, w, h), self.k);
        if let Some(col) = inside {
            ink::tile(self.s, a, r * k, 0.0, col, Edge::Solid);
        }
        if let Some((col, line)) = edge {
            ink::tile(self.s, a, r * k, line * k, col, Edge::Solid);
        }
    }

    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, col: Rgb, w: f64) {
        let (a, b, w) = (self.at(x0, y0), self.at(x1, y1), w * self.k);
        if y0 == y1 || x0 == x1 {
            let half = (w / 2.0).max(0.5);
            let (l, t) = (
                rnd(a.0.min(b.0) - if x0 == x1 { half } else { 0.0 }),
                rnd(a.1.min(b.1) - if y0 == y1 { half } else { 0.0 }),
            );
            let thick = rnd(w).max(1);
            let r = if y0 == y1 {
                Rect::new(l, t, rnd((a.0 - b.0).abs()), thick)
            } else {
                Rect::new(l, t, thick, rnd((a.1 - b.1).abs()))
            };
            self.s.fill(col, r);
        } else {
            ink::line(self.s, a, b, w, col);
        }
    }

    fn arc(&mut self, x: f64, y: f64, r: f64, from: f64, to: f64, col: Rgb, w: f64) {
        let at = self.at(x, y);
        self.c.paint.arc(self.s, at, r * self.k, from, to, w * self.k, col);
    }

    fn dot(&mut self, x: f64, y: f64, r: f64, col: Rgb) {
        ink::dot(self.s, self.at(x, y), r * self.k, col);
    }

    /// An icon, its lines `line` units thick on its own 24-unit square.
    fn icon(&mut self, name: &str, x: f64, y: f64, size: f64, col: Rgb, line: f64) {
        let at = self.at(x, y);
        self.c.paint.icon(self.s, name, at, size * self.k, line * size / 24.0 * self.k, col, 0);
    }

    /// The ship around its middle: "ship" from above, or "ship_front".
    fn ship(&mut self, name: &str, x: f64, y: f64, size: f64, col: Rgb, line: f64, turn: u8) {
        let at = self.at(x, y);
        self.c.paint.icon(self.s, name, at, size * self.k, 0.0, HULL_FILL, turn);
        self.c.paint.icon(self.s, name, at, size * self.k, line * self.k, col, turn);
    }

    /// Text with its capitals centred on y; side: 'l', 'c' or 'r'. Returns its width.
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, x: f64, y: f64, text: &str, size: f64, col: Rgb, side: char, bold: bool) -> f64 {
        let at = self.at(x, y);
        self.c.paint.words(self.s, text, at, size, col, side, bold) / self.k
    }

    fn t(&mut self, x: f64, y: f64, text: &str, size: f64, col: Rgb, side: char) -> f64 {
        self.put(x, y, text, size, col, side, false)
    }

    fn b(&mut self, x: f64, y: f64, text: &str, size: f64, col: Rgb, side: char) -> f64 {
        self.put(x, y, text, size, col, side, true)
    }

    fn width(&self, text: &str, size: f64, bold: bool) -> f64 {
        self.c.paint.words_width(text, size, bold) / self.k
    }

    /// The text and size that fit in `room`: smaller first, down to three quarters, then cut short.
    fn fit(&self, text: &str, size: f64, room: f64, bold: bool) -> (String, f64) {
        let wide = self.width(text, size, bold);
        if wide <= room {
            return (text.into(), size);
        }
        let less = (size * room / wide).floor();
        if less >= size * 0.72 {
            return (text.into(), less);
        }
        let size = (size * 0.72).ceil();
        let mut short: Vec<char> = text.chars().collect();
        while short.len() > 1 {
            short.pop();
            let cut = format!("{}…", short.iter().collect::<String>().trim_end());
            if self.width(&cut, size, bold) <= room {
                return (cut, size);
            }
        }
        (text.into(), size)
    }

    #[allow(clippy::too_many_arguments)]
    fn fitted(&mut self, x: f64, y: f64, text: &str, size: f64, col: Rgb, side: char, bold: bool, room: f64) -> f64 {
        let (text, size) = self.fit(text, size, room, bold);
        self.put(x, y, &text, size, col, side, bold)
    }

    /// A big number from x, with its unit in grey standing on the same line, in at most `room`.
    #[allow(clippy::too_many_arguments)]
    fn big(&mut self, x: f64, y: f64, value: &str, unit: &str, size: f64, col: Rgb, small: f64, room: f64) {
        let gap = (size / 12.0).max(6.0);
        let left = room - gap - self.width(unit, small, false);
        let wide = self.width(value, size, true);
        let size = if wide > left { (size * left / wide).floor() } else { size };
        let w = self.b(x, y, value, size, col, 'l');
        // capitals are 0.7 of the size, so this puts both on one baseline
        self.t(x + w + gap, y + (size - small) * 0.35, unit, small, self.grey, 'l');
    }

    /// The colour of a level from 0 to 1.
    fn level(&self, v: f64) -> Rgb {
        if v > 0.5 {
            self.white
        } else if v > 0.2 {
            self.warn
        } else {
            self.red
        }
    }

    // ---- the parts every page has ----

    fn button(&mut self, b: &Button, small: bool) {
        let c = self.c;
        let (w, h) = if small { SMALL } else { TILE };
        let (x, y, side) = middle_of(c, &b.id);
        let (l, t) = (x - w / 2.0, y - h / 2.0);
        let col = match b.look {
            Look::Ready | Look::Sent => self.white,
            Look::On | Look::Moving(_) => self.accent,
            Look::Off => self.off,
            Look::Next => BLACK,
            Look::Danger => self.red,
            Look::Warn => self.warn,
            Look::Nothing => self.faint,
        };
        let words = match b.look {
            Look::Ready => self.grey,
            Look::On | Look::Moving(_) | Look::Sent => self.white,
            _ => col,
        };
        match b.look {
            Look::On => self.tile(l, t, w, h, 8.0, Some(self.lit), Some((self.accent, 2.0))),
            Look::Next => self.tile(l, t, w, h, 8.0, Some(self.white), None),
            Look::Warn => self.tile(l, t, w, h, 8.0, Some(self.warn_fill), Some((self.warn, 2.0))),
            Look::Moving(_) | Look::Sent => {
                let (on, gap, col) = if b.look == Look::Sent { (3.0, 5.0, self.grey) } else { (7.0, 5.0, self.accent) };
                let edge = Edge::Dashed(rnd(on * self.k), rnd(gap * self.k));
                let r = self.rect(l, t, w, h);
                ink::tile(self.s, r, 8.0 * self.k, 2.0 * self.k, col, edge);
            }
            _ => {}
        }
        if let Look::Moving(part) = b.look {
            let (from, wide, y) = (l + 10.0, w - 20.0, t + h - 9.0);
            self.fill(from, y, wide, 4.0, self.faint);
            match part {
                Some(v) => self.fill(from, y, wide * v.clamp(0.02, 1.0), 4.0, self.accent),
                None => {
                    // the game only says that it's moving, so this goes to and fro
                    let to = (c.t * 0.9).rem_euclid(2.0);
                    let to = if to > 1.0 { 2.0 - to } else { to };
                    self.fill(from + wide * 0.65 * to, y, wide * 0.35, 4.0, self.accent);
                }
            }
        }
        // the mark on the screen's edge, beside the button itself
        let full = matches!(b.look, Look::On | Look::Next | Look::Warn);
        let mark = match b.look {
            Look::On | Look::Moving(_) => self.accent,
            Look::Next => self.white,
            Look::Ready | Look::Sent => self.grey,
            Look::Danger => self.red,
            Look::Warn => self.warn,
            _ => self.faint,
        };
        let across = side == 'T' || side == 'B';
        let long = match (full, small) {
            (true, _) if across => w - 8.0,
            (true, _) => h,
            (false, true) => 24.0,
            _ => 30.0,
        };
        let thick = if full { 7.0 } else { 5.0 };
        match side {
            'L' => self.fill(0.0, y - long / 2.0, thick, long, mark),
            'R' => self.fill(BASE - thick, y - long / 2.0, thick, long, mark),
            'T' => self.fill(x - long / 2.0, 0.0, long, thick, mark),
            _ => self.fill(x - long / 2.0, BASE - thick, long, thick, mark),
        }
        let caption = effects::label_text(c, &b.id, x / BASE, y / BASE, &b.caption);
        let moving = matches!(b.look, Look::Moving(_));
        match b.icon {
            Some(icon) if small => {
                let sign = icon == "plus" || icon == "minus";
                let (size, line) = if sign { (26.0, 2.6) } else { (38.0, 2.2) };
                self.icon(icon, x, y, size, col, line);
            }
            Some(icon) => {
                let named = b.look != Look::Nothing && !caption.is_empty();
                self.icon(icon, x, if named { y - 11.0 } else { y }, 42.0, col, 2.2);
                if named {
                    let size = if caption.chars().count() < 7 || caption.contains('×') { 18.0 } else { 16.5 };
                    let text = caption.replace('\n', " ");
                    self.fitted(x, y + if moving { 22.0 } else { 26.0 }, &text, size, words, 'c', true, w + 6.0);
                }
            }
            // your own button, with only its words
            None => {
                let lines: Vec<&str> = caption.split('\n').take(3).collect();
                let step = 23.0;
                for (i, text) in lines.iter().enumerate() {
                    let y = y + (i as f64 - (lines.len() as f64 - 1.0) / 2.0) * step;
                    self.fitted(
                        x,
                        y,
                        text,
                        21.0,
                        if b.look == Look::Ready { self.white } else { words },
                        'c',
                        true,
                        w - 4.0,
                    );
                }
            }
        }
        let k = effects::label_k(c, &b.id, y / BASE, x / BASE);
        if k > 0.0 {
            let (w, h) = (w + 16.0, h + 12.0);
            let r = self.rect(x - w / 2.0, y - h / 2.0, w, h);
            c.fx_boxes.borrow_mut().push((r, effects::level(k)));
        }
    }

    /// The same four things on every page: the master mode, the clock and link, which MFD this is, and one number.
    fn corners(&mut self, view: View, small: (&'static str, String, Rgb)) {
        let (c, d) = (self.c, self.d());
        let (mode, col) = match (c.story.moment, d.master_mode) {
            (Moment::Foot, _) => ("FOOT", self.white),
            (Moment::Waiting, _) => ("--", self.off),
            (_, Some((_, false))) => (if nav(d) { "NAV" } else { "SCM" }, self.warn), // still changing
            (_, Some(("NAV", _))) => ("NAV", self.accent),
            (_, Some((m, _))) => (m, self.white),
            _ if d.nav => ("NAV", self.accent),
            _ => ("SCM", self.white),
        };
        // a FMP18 display's glass has round corners, so there they sit further in
        let (dx, dy) = if c.panel_size.0 == c.panel_size.1 { (14.0, 12.0) } else { (0.0, 0.0) };
        let (left, right, top, bottom) = (46.0 + dx, 722.0 - dx, dy, -dy);
        self.fitted(left, 34.0 + top, mode, 30.0, col, 'c', true, 76.0);
        self.t(left, 62.0 + top, "MODE", 16.0, self.grey, 'c');
        let clock = hangar::clock(util::now(), c.clock_style(), false);
        self.t(right, 34.0 + top, &clock, 26.0, self.white, 'c');
        let (link, col) = if c.hw.mfd.is_none() && c.args.snapshot.is_none() {
            ("NO MFD", self.warn)
        } else if d.live {
            ("LIVE", self.accent)
        } else if d.source == "TLM" {
            ("NO LINK", self.red)
        } else {
            (d.source, self.warn)
        };
        let w = self.width(link, 16.0, false);
        self.t(right + 5.0, 62.0 + top, link, 16.0, self.grey, 'c');
        self.dot(right - 6.0 - w / 2.0, 62.0 + top, 5.0, col);
        let (which, name) = match view {
            View::Fly => (0, "FLY"),
            View::Ship => (1, "SHIP"),
            View::Fight => (2, "FIGHT"),
        };
        self.b(left, 722.0 + bottom, name, 22.0, self.white, 'c');
        for i in 0..3 {
            let col = if i == which { self.accent } else { self.faint };
            self.fill(left - 22.0 + i as f64 * 16.0, 744.0 + bottom, 12.0, 4.0, col);
        }
        let (icon, value, col) = small;
        self.icon(icon, right, 706.0 + bottom, 30.0, col, 2.1);
        self.b(right, 738.0 + bottom, &value, 22.0, col, 'c');
    }

    /// Which moment this is, and how it's known.
    fn phase(&mut self, name: &str, why: &str) {
        let (a, b) = (self.width(name, 24.0, true), self.width(why, 19.0, false));
        let (gap, room) = (12.0, 560.0);
        let (why, size) =
            if a + gap + b > room { self.fit(why, 19.0, room - a - gap, false) } else { (why.into(), 19.0) };
        let b = self.width(&why, size, false);
        let x = BASE / 2.0 - (a + if why.is_empty() { 0.0 } else { gap + b }) / 2.0;
        self.b(x, 126.0, name, 24.0, self.white, 'l');
        self.t(x + a + gap, 127.5, &why, size, self.grey, 'l');
    }

    fn event(&mut self, e: &Line) {
        let (y, h) = (586.0, 72.0);
        let (words, small, icon) = match e.level {
            Level::Calm => (self.white, self.grey, self.grey),
            Level::Info => (self.white, self.grey, self.accent),
            Level::Warn => (self.warn, self.white, self.warn),
            Level::Alert => (BLACK, BLACK, BLACK),
        };
        match e.level {
            Level::Calm => self.line(104.0, y, 664.0, y, self.faint, 2.0),
            Level::Info => self.tile(104.0, y, 560.0, h, 8.0, Some(self.lit), Some((self.accent, 2.0))),
            Level::Warn => self.tile(104.0, y, 560.0, h, 8.0, Some(self.warn_fill), Some((self.warn, 2.0))),
            Level::Alert => self.tile(104.0, y, 560.0, h, 8.0, Some(self.red), None),
        }
        self.icon(e.icon, 134.0, y + h / 2.0, 36.0, icon, 2.2);
        let mut room = 486.0;
        if let Some((what, icon)) = e.press {
            let (fill, words) = match e.level {
                Level::Warn => (self.warn, BLACK),
                Level::Alert => (BLACK, self.white),
                Level::Info => (self.accent, BLACK),
                Level::Calm => (self.faint, self.white),
            };
            let w = 14.0 + 26.0 + 8.0 + self.width(what, 21.0, true) + 14.0;
            self.tile(652.0 - w, y + 15.0, w, 42.0, 6.0, Some(fill), None);
            self.icon(icon, 652.0 - w + 27.0, y + 36.0, 26.0, words, 2.4);
            self.b(652.0 - w + 48.0, y + 36.0, what, 21.0, words, 'l');
            room -= w;
        } else if !e.age.is_empty() {
            room -= self.t(656.0, y + h / 2.0, &e.age, 20.0, self.grey, 'r') + 12.0;
        }
        self.fitted(166.0, y + 24.0, &e.title, 26.0, words, 'l', true, room);
        self.fitted(166.0, y + 52.0, &e.why, 19.0, small, 'l', e.level == Level::Alert, room);
    }

    fn bar(&mut self, x: f64, y: f64, w: f64, v: Option<f64>, icon: &str) {
        let low = v.is_some_and(|v| v <= 0.35);
        let very = v.is_some_and(|v| v <= 0.10);
        let col = if very {
            self.red
        } else if low {
            self.warn
        } else {
            self.accent
        };
        self.icon(icon, x + 15.0, y, 28.0, if low { col } else { self.grey }, 2.1);
        let (from, wide) = (x + 42.0, w - 110.0);
        self.fill(from, y - 1.5, wide, 3.0, self.faint);
        if let Some(v) = v {
            self.fill(from, y - 6.0, wide * v.clamp(0.0, 1.0), 12.0, col);
            for q in [0.25, 0.5, 0.75] {
                if v > q + 0.02 {
                    self.fill(from + wide * q - 1.5, y - 6.0, 3.0, 12.0, BLACK);
                }
            }
        }
        self.b(x + w, y, &percent(v), 24.0, if low { col } else { self.white }, 'r');
    }

    fn fuel(&mut self, y: f64) {
        let d = self.d();
        self.bar(108.0, y, 266.0, d.h2, "h2");
        self.bar(398.0, y, 266.0, d.qt, "qt");
    }

    /// The ship, with a shield on each side it has one.
    fn shield_ring(&mut self, x: f64, y: f64, r: f64, size: f64) {
        let d = self.d();
        let off = d.state_of("shields") == Some(false);
        let one = [d.shield.unwrap_or(0.0)];
        let faces: &[f64] = if d.shield_faces.is_empty() && d.shield.is_some() { &one } else { &d.shield_faces };
        // (its middle, how far it reaches either way)
        let spans: &[(f64, f64)] = match faces.len() {
            1 => &[(0.0, 180.0)],
            2 => &[(0.0, 83.0), (180.0, 83.0)],
            _ => &[(0.0, 38.0), (180.0, 38.0), (270.0, 38.0), (90.0, 38.0)],
        };
        for (i, (a, half)) in spans.iter().enumerate() {
            let v = faces.get(i).copied();
            let down = !off && v.is_some_and(|v| v <= 0.02);
            self.arc(x, y, r, a - half, a + half, if down { self.red } else { self.faint }, 4.0);
            if let Some(v) = v.filter(|_| !off && !down) {
                let col = if v > 0.5 { self.accent } else { self.level(v) };
                self.arc(x, y, r, a - half * v, a + half * v, col, 13.0);
            }
        }
        let hull = d.hull.map(|h| self.hull_color(h)).unwrap_or(self.white);
        self.ship("ship", x, y + 4.0, size, hull, 2.5, 0);
    }

    fn hull_color(&self, h: f64) -> Rgb {
        if h >= story::HULL_LOW {
            self.white
        } else if h > 0.25 {
            self.warn
        } else {
            self.red
        }
    }

    /// (the shield in words, its colour)
    fn shield_words(&self) -> (String, Rgb) {
        let d = self.d();
        match (d.state_of("shields"), d.shield) {
            (Some(false), _) => ("OFF".into(), self.off),
            (_, None) => ("--".into(), self.off),
            (_, v @ Some(level)) => (percent(v), self.level(level)),
        }
    }

    /// The first shield that's down, in words.
    fn face_down(&self) -> Option<&'static str> {
        let d = self.d();
        if d.state_of("shields") != Some(true) {
            return None;
        }
        let i = d.shield_faces.iter().position(|f| *f <= 0.02)?;
        story::face_names(d.shield_faces.len()).get(i).copied()
    }

    fn frame(&mut self) {
        // an alert has its own, moving frame
        if !self.c.alerting() {
            let (r, w) = (self.rect(0.0, 0.0, BASE, BASE), rnd(8.0 * self.k));
            self.s.draw_rect(self.red, r, w);
        }
    }

    // ---- FLY ----

    fn height(&mut self, right_free: bool) {
        let d = self.d();
        let (alt, vs) = (d.radar_alt.or(if d.landed == Some(true) { Some(0.0) } else { None }), d.vsi.unwrap_or(0.0));
        let vs = if d.landed == Some(true) { 0.0 } else { vs };
        self.t(112.0, 176.0, "HEIGHT", 20.0, self.grey, 'l');
        self.big(108.0, 250.0, &whole(alt), "m", 132.0, self.white, 36.0, 240.0);
        let col = if sinking(d) { self.red } else { self.white };
        let (moving, down) = (vs.abs() >= 0.5, vs < 0.0);
        let name = if !moving {
            "CLIMB"
        } else if down {
            "SINKING"
        } else {
            "CLIMBING"
        };
        self.t(112.0, 372.0, name, 20.0, self.grey, 'l');
        self.big(112.0, 414.0, &whole(Some(vs.abs())), "m/s", 58.0, col, 24.0, 140.0);
        if moving {
            let (tip, tail) = if down { (431.0, 396.0) } else { (397.0, 432.0) };
            let back = if down { -13.0 } else { 13.0 };
            self.line(276.0, tail, 276.0, tip, col, 4.0);
            self.line(263.0, tip + back, 276.0, tip, col, 4.0);
            self.line(289.0, tip + back, 276.0, tip, col, 4.0);
        }
        self.t(112.0, 486.0, "SPEED", 20.0, self.grey, 'l');
        self.big(112.0, 528.0, &whole(d.speed), "m/s", 58.0, self.white, 24.0, 200.0);
        let ground = 552.0;
        let high = alt.unwrap_or(100.0).clamp(0.0, 100.0);
        let y = ground - 52.0 - high * 2.6;
        self.line(330.0, ground, 672.0, ground, self.grey, 3.0);
        for i in 0..12 {
            let x = 338.0 + i as f64 * 29.0;
            self.line(x, ground + 4.0, x - 10.0, ground + 18.0, self.faint, 2.0);
        }
        let mut dash = y + 52.0;
        while high > 0.0 && dash < ground - 6.0 {
            self.line(500.0, dash, 500.0, (dash + 5.0).min(ground - 4.0), self.faint, 2.0);
            dash += 11.0;
        }
        self.ship("ship_front", 500.0, y, 208.0 * 1.35, self.white, 2.5, 0);
        if story::gear_down(d) {
            for x in [-46.0, 0.0, 46.0] {
                self.line(500.0 + x, y + if x == 0.0 { 28.0 } else { 18.0 }, 500.0 + x, y + 38.0, self.accent, 5.0);
                self.arc(500.0 + x, y + 44.0, 7.0, 0.0, 360.0, self.accent, 4.0);
            }
        }
        if !right_free {
            return;
        }
        // the last 100 metres, down the free side
        for m in (0..=100).step_by(10) {
            let (y, long) = (ground - m as f64 * 3.8, m % 50 == 0);
            let (x, col) = if long { (730.0, self.grey) } else { (744.0, self.faint) };
            self.line(x, y, 756.0, y, col, if long { 3.0 } else { 2.0 });
            if long {
                self.t(722.0, y, &m.to_string(), 20.0, self.grey, 'r');
            }
        }
        if alt.is_some() {
            let y = ground - high * 3.8;
            self.fill(752.0, y, 6.0, ground - y, self.accent);
            for i in 0..10 {
                // a pointer: a triangle, a line at a time
                let i = i as f64;
                self.fill(740.0 - 1.6 * (i + 1.0), y - i - 1.0, 1.6, 2.0 * i + 2.0, self.accent);
            }
        }
    }

    fn heading(&mut self) {
        let Some(h) = self.d().heading else { return };
        let mut mark = (((h - 47.0) / 5.0).ceil() * 5.0) as i64;
        while (mark as f64) < h + 47.0 {
            let (x, long) = (384.0 + (mark as f64 - h) * 6.0, mark.rem_euclid(30) == 0);
            let (top, col, w) = if long { (166.0, self.grey, 3.0) } else { (176.0, self.faint, 2.0) };
            self.line(x, top, x, 188.0, col, w);
            if long && (112.0..656.0).contains(&x) {
                let deg = mark.rem_euclid(360);
                let name = match deg {
                    0 => "N".to_string(),
                    90 => "E".into(),
                    180 => "S".into(),
                    270 => "W".into(),
                    _ => format!("{:02}", deg / 10),
                };
                self.t(x, 208.0, &name, 20.0, self.grey, 'c');
            }
            mark += 5;
        }
        self.tile(344.0, 148.0, 80.0, 40.0, 6.0, Some(BLACK), Some((self.white, 2.0)));
        self.b(384.0, 168.0, &format!("{:03}", h.round() as i64 % 360), 30.0, self.white, 'c');
        for i in 0..9 {
            let i = i as f64;
            self.fill(384.0 - 0.8 * (i + 1.0), 192.0 + i, 1.6 * (i + 1.0), 1.0, self.accent);
        }
    }

    fn flight(&mut self) {
        let d = self.d();
        self.heading();
        let (x, y) = (364.0, 384.0);
        self.arc(x, y, 132.0, 225.0, 495.0, self.faint, 6.0);
        let level = d.boost.and_then(|b| b.1);
        let col = match level {
            Some(v) if v <= 0.4 => self.warn,
            _ => self.accent,
        };
        if let Some(v) = level {
            self.arc(x, y, 132.0, 225.0, 225.0 + 270.0 * v.clamp(0.0, 1.0), col, 14.0);
        }
        self.t(x, 314.0, "SPEED", 20.0, self.grey, 'c');
        self.fitted(x, 372.0, &whole(d.speed), 96.0, self.white, 'c', true, 218.0);
        self.t(x, 426.0, "m/s", 22.0, self.grey, 'c');
        self.icon("boost", x - 34.0, 482.0, 30.0, col, 2.1);
        self.b(x - 14.0, 482.0, &percent(level), 26.0, self.white, 'l');
        let alt = d.altitude.or(d.radar_alt);
        let (alt, unit) = match alt {
            Some(m) if m.abs() >= 99_950.0 => (format!("{:.0}", m / 1000.0), "ALT km"),
            Some(m) if m.abs() >= 1000.0 => (format!("{:.1}", m / 1000.0), "ALT km"),
            other => (whole(other), "ALT m"),
        };
        let g = d.g.map(|g| format!("{:.1}", g.0)).unwrap_or("--".into());
        for (y, name, v) in [(262.0, unit, alt), (352.0, "V/S", whole(d.vsi)), (442.0, "G", g)] {
            self.t(112.0, y, name, 20.0, self.grey, 'l');
            self.fitted(112.0, y + 36.0, &v, 44.0, self.white, 'l', true, 108.0);
        }
        self.line(528.0, 244.0, 528.0, 512.0, self.faint, 2.0);
        self.icon("pin", 560.0, 262.0, 32.0, self.accent, 2.1);
        self.t(584.0, 262.0, "NEAR", 20.0, self.grey, 'l');
        let place = d.place.last().map(|p| p.as_str()).unwrap_or("OPEN SPACE");
        self.fitted(546.0, 304.0, place, 32.0, self.white, 'l', true, 200.0);
        self.icon("qt", 560.0, 372.0, 32.0, self.accent, 2.1);
        self.t(584.0, 372.0, "JUMP TO", 20.0, self.grey, 'l');
        match &d.wp_name {
            Some(name) => {
                self.fitted(546.0, 414.0, name, 38.0, self.white, 'l', true, 200.0);
                if let Some(km) = d.wp_range {
                    let (v, unit) = far(km);
                    self.big(546.0, 466.0, &v, &unit, 44.0, self.white, 24.0, 200.0);
                }
            }
            None => {
                self.b(546.0, 414.0, "NOT SET", 32.0, self.off, 'l');
                self.t(546.0, 450.0, "Pick it on the map", 19.0, self.grey, 'l');
            }
        }
        self.fuel(552.0);
    }

    /// NAV, SPOOL, ALIGN, JUMP: what's done, and where you are.
    fn steps(&mut self, at: usize) {
        for (i, name) in ["NAV", "SPOOL", "ALIGN", "JUMP"].iter().enumerate() {
            let x = 150.0 + i as f64 * 156.0;
            if i < 3 {
                self.line(x + 22.0, 172.0, x + 134.0, 172.0, if i < at { self.accent } else { self.faint }, 4.0);
            }
            match i {
                i if i < at => {
                    self.dot(x, 172.0, 17.0, self.accent);
                    self.icon("accept", x, 172.0, 22.0, BLACK, 3.4);
                }
                i if i == at => {
                    self.dot(x, 172.0, 17.0, self.lit);
                    self.arc(x, 172.0, 17.0, 0.0, 360.0, self.accent, 4.0);
                }
                _ => self.arc(x, 172.0, 17.0, 0.0, 360.0, self.off, 3.0),
            }
            self.put(x, 206.0, name, 20.0, if i <= at { self.white } else { self.off }, 'c', i == at);
        }
    }

    fn jump(&mut self) {
        let d = self.d();
        let idle = crate::telemetry::Jump::default();
        let j = d.jump.as_ref().unwrap_or(&idle);
        let place = d.wp_name.as_deref();
        if j.state == "TRAVELING" || d.quantum {
            self.steps(3);
            self.t(384.0, 262.0, "ARRIVING IN", 22.0, self.grey, 'c');
            let eta = j.eta.map(duration).unwrap_or("--".into());
            self.fitted(384.0, 342.0, &eta, 148.0, self.white, 'c', true, 520.0);
            let part = match (d.wp_range, self.c.story.jump_from) {
                (Some(left), Some(from)) if from > 0.0 => (1.0 - left / from).clamp(0.0, 1.0),
                _ => 0.0,
            };
            self.line(150.0, 456.0, 618.0, 456.0, self.faint, 6.0);
            self.line(150.0, 456.0, 150.0 + 468.0 * part, 456.0, self.accent, 10.0);
            self.dot(150.0, 456.0, 9.0, self.accent);
            self.dot(618.0, 456.0, 13.0, BLACK);
            self.arc(618.0, 456.0, 13.0, 0.0, 360.0, self.white, 4.0);
            self.ship("ship", 150.0 + 468.0 * part, 456.0, 64.0, self.white, 2.0, 1);
            if let Some(km) = d.wp_range {
                let (v, unit) = far(km);
                self.b(140.0, 504.0, &format!("{v} {unit} to go"), 28.0, self.white, 'l');
            }
            self.fitted(628.0, 504.0, place.unwrap_or("UNKNOWN"), 28.0, self.white, 'r', true, 250.0);
            self.fuel(550.0);
            return;
        }
        let aligning = j.state == "ALIGNING";
        let spooled = j.spool >= 0.99;
        self.steps(match (aligning, spooled) {
            (true, true) => 2,
            (true, false) => 1,
            _ => nav(d) as usize,
        });
        let (x, y) = (290.0, 394.0);
        self.arc(x, y, 142.0, 0.0, 360.0, self.faint, 6.0);
        self.arc(x, y, 116.0, 0.0, 360.0, self.faint, 6.0);
        if aligning {
            self.arc(x, y, 142.0, 0.0, 360.0 * j.spool, self.accent, 8.0);
            self.arc(x, y, 116.0, 0.0, 360.0 * j.calibration, self.white, 14.0);
            let (v, name) = if spooled { (j.calibration, "ALIGNED") } else { (j.spool, "SPOOLED") };
            self.b(x, 384.0, &percent(Some(v)), 80.0, self.white, 'c');
            self.t(x, 440.0, name, 22.0, self.grey, 'c');
        } else {
            let (big, small) = match j.state.as_str() {
                "COOLDOWN" => ("COOLING", "wait to jump again"),
                "OFF" => ("OFF", "the drive has no power"),
                "IDLE" => ("READY", if nav(d) { "press JUMP" } else { "press NAV first" }),
                _ => ("NO DRIVE", "this ship can't jump"),
            };
            self.fitted(x, 384.0, big, 54.0, if big == "READY" { self.white } else { self.off }, 'c', true, 190.0);
            self.fitted(x, 432.0, small, 20.0, self.grey, 'c', false, 190.0);
        }
        self.t(470.0, 284.0, "TO", 20.0, self.grey, 'l');
        self.fitted(
            470.0,
            324.0,
            place.unwrap_or("NOT SET"),
            42.0,
            if place.is_some() { self.white } else { self.off },
            'l',
            true,
            270.0,
        );
        match d.wp_range.filter(|_| place.is_some()) {
            Some(km) => {
                let (v, unit) = far(km);
                self.b(470.0, 384.0, &format!("{v} {unit}"), 34.0, self.white, 'l');
            }
            None => {
                self.t(470.0, 384.0, "Pick it on the map", 21.0, self.grey, 'l');
            }
        }
        self.t(470.0, 440.0, "JUMP FUEL", 20.0, self.grey, 'l');
        let low = d.qt.is_some_and(|q| q <= 0.2);
        self.b(470.0, 480.0, &percent(d.qt), 46.0, if low { self.warn } else { self.white }, 'l');
        if aligning {
            self.t(470.0, 522.0, "Hold the nose on it", 21.0, self.grey, 'l');
        }
    }

    // ---- you ----

    fn place(&mut self) {
        let d = self.d();
        self.icon("pin", 132.0, 190.0, 42.0, self.accent, 2.1);
        let place = d.place.last().map(|p| p.as_str()).unwrap_or("UNKNOWN PLACE");
        self.fitted(166.0, 190.0, place, 44.0, self.white, 'l', true, 496.0);
        let around: Vec<&str> = d.place.iter().rev().skip(1).map(|p| p.as_str()).collect();
        let around = if around.is_empty() { "The game doesn't say more".into() } else { around.join(", ") };
        self.fitted(166.0, 232.0, &around, 24.0, self.grey, 'l', false, 496.0);
        // from the game's log if telemetry doesn't say
        let logged = || self.c.gl_state().filter(|_| self.c.gamelog_running()).and_then(|g| g.armistice);
        let (col, name, why) = match d.armistice.or_else(logged) {
            Some(true) => (self.accent, "ARMISTICE", "No weapons here".to_string()),
            Some(false) => (self.grey, "NO ARMISTICE", d.jurisdiction.clone().unwrap_or("No law here".into())),
            None => (self.off, "ARMISTICE", "Not known".into()),
        };
        self.icon("shield", 132.0, 284.0, 32.0, col, 2.1);
        let w = self.b(166.0, 284.0, name, 26.0, self.white, 'l');
        self.fitted(656.0, 284.0, &why, 21.0, self.grey, 'r', false, 470.0 - w);
        self.line(104.0, 322.0, 664.0, 322.0, self.faint, 2.0);
        self.icon("task", 132.0, 360.0, 38.0, self.grey, 2.1);
        self.t(166.0, 360.0, "CONTRACT", 20.0, self.grey, 'l');
        let Some(job) = &d.contract else {
            self.b(112.0, 420.0, "NONE TRACKED", 31.0, self.off, 'l');
            self.t(112.0, 460.0, "Track one in the game, and its next step shows here.", 21.0, self.grey, 'l');
            return;
        };
        if let Some(end) = job.ends_at {
            let left = end - util::now();
            self.b(656.0, 360.0, &duration(left), 40.0, if left < 300.0 { self.warn } else { self.white }, 'r');
        }
        let text = if job.objective.is_empty() { &job.title } else { &job.objective };
        for (i, line) in self.lines(text, 31.0, 540.0, 2).iter().enumerate() {
            self.b(112.0, 410.0 + 38.0 * i as f64, line, 31.0, self.white, 'l');
        }
        if job.total > 0 {
            let n = job.total.min(12);
            let step = 440.0 / n as f64;
            for i in 0..n {
                let done = i * job.total < job.done * n;
                self.fill(
                    112.0 + step * i as f64,
                    512.0,
                    step - 8.0,
                    12.0,
                    if done { self.accent } else { self.faint },
                );
            }
            self.b(656.0, 518.0, &format!("{} of {}", job.done, job.total), 26.0, self.white, 'r');
        }
    }

    /// Text on at most `most` lines of `room`.
    fn lines(&self, text: &str, size: f64, room: f64, most: usize) -> Vec<String> {
        let mut out: Vec<String> = vec![String::new()];
        for word in text.split_whitespace() {
            let full = out.len() >= most;
            let last = out.last_mut().expect("there's always one");
            let longer = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
            if last.is_empty() || self.width(&longer, size, true) <= room {
                *last = longer;
            } else if !full {
                out.push(word.into());
            } else {
                *last = format!("{last}…");
                break;
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn ring(&mut self, x: f64, y: f64, r: f64, v: Option<f64>, icon: &str, name: &str, words: &str, low: bool) {
        let large = r > 80.0;
        let col = if low { self.warn } else { self.accent };
        self.arc(x, y, r, 0.0, 360.0, self.faint, 6.0);
        if let Some(v) = v {
            self.arc(x, y, r, 0.0, 360.0 * v.clamp(0.0, 1.0), col, if large { 14.0 } else { 11.0 });
        }
        let (up, size, text) = if large { (50.0, 44.0, 70.0) } else { (20.0, 32.0, 32.0) };
        self.icon(icon, x, y - up, size, if low { col } else { self.grey }, 2.1);
        self.fitted(x, y + 16.0, words, text, if low { col } else { self.white }, 'c', true, r * 1.6);
        self.t(x, y + r + 24.0, name, 20.0, self.grey, 'c');
    }

    fn body(&mut self) {
        let d = self.d();
        let low = |v: Option<f64>, at: f64| v.is_some_and(|v| v <= at);
        self.ring(222.0, 318.0, 108.0, d.oxygen, "air", "AIR", &percent(d.oxygen), low(d.oxygen, 0.3));
        self.ring(424.0, 218.0, 58.0, d.health, "heart", "HEALTH", &percent(d.health), low(d.health, 0.5));
        self.ring(576.0, 218.0, 58.0, d.food, "food", "FOOD", &percent(d.food), low(d.food, 0.25));
        self.ring(424.0, 396.0, 58.0, d.water, "water", "WATER", &percent(d.water), low(d.water, 0.25));
        let odd = d.body_temp.is_some_and(|t| !(35.5..=38.5).contains(&t));
        let warmth = d.body_temp.map(|_| 1.0);
        let temp = d.body_temp.map(|t| format!("{t:.0}°")).unwrap_or("--".into());
        self.ring(576.0, 396.0, 58.0, warmth, "temp", "BODY", &temp, odd);
        self.line(104.0, 508.0, 664.0, 508.0, self.faint, 2.0);
        self.icon("heart", 124.0, 544.0, 30.0, self.grey, 2.1);
        self.b(148.0, 544.0, &format!("{} bpm", whole(d.heart_rate)), 26.0, self.white, 'l');
        self.icon("temp", 280.0, 544.0, 30.0, self.grey, 2.1);
        self.b(302.0, 544.0, &format!("{}° outside", whole(d.ext_temp)), 26.0, self.white, 'l');
        let (col, words) = match d.breathable {
            Some(true) => (self.accent, "Air is fine"),
            Some(false) => (self.warn, "Keep helmet on"),
            None => (self.off, "Air unknown"),
        };
        self.icon("air", 494.0, 544.0, 30.0, col, 2.1);
        self.fitted(516.0, 544.0, words, 26.0, self.white, 'l', true, 148.0);
    }

    // ---- SHIP ----

    fn start(&mut self) {
        let d = self.d();
        let state = |k: &str| d.state_of(k) == Some(true);
        let power = d.power.get("PWR") == Some(&true);
        let ready = state("flight_ready");
        let doors = match (d.doors_open, d.doors_locked) {
            (Some(true), _) => (false, "OPEN"),
            (_, Some(true)) => (true, "LOCKED"),
            (_, Some(false)) => (false, "NOT LOCKED"),
            _ => (false, "--"),
        };
        let off = |on: bool| (on, if on { "ON" } else { "OFF" });
        let rows = [
            ("power", "POWER", off(power)),
            ("ready", "FLIGHT READY", (ready, "PRESS READY")),
            ("thr", "ENGINES", off(state("engines"))),
            ("shield", "SHIELDS", off(state("shields"))),
            ("doors", "DOORS", doors),
        ];
        for (i, (icon, name, (done, words))) in rows.iter().enumerate() {
            let y = 182.0 + i as f64 * 56.0;
            let next = i == 1 && !done;
            if next {
                self.tile(112.0, y - 26.0, 544.0, 52.0, 8.0, Some(self.white), None);
            }
            let col = if next {
                BLACK
            } else if *done {
                self.white
            } else {
                self.grey
            };
            self.icon(icon, 144.0, y, 34.0, if *done { self.accent } else { col }, 2.1);
            self.put(178.0, y, name, 27.0, col, 'l', next || *done);
            if *done {
                self.icon("accept", 632.0, y, 30.0, self.accent, 3.0);
            } else {
                self.put(642.0, y, words, 24.0, if next { BLACK } else { self.off }, 'r', next);
            }
        }
        self.systems(510.0);
    }

    fn systems(&mut self, y: f64) {
        let d = self.d();
        for (i, (name, icon, _)) in SYSTEMS.iter().enumerate() {
            let x = 135.0 + i as f64 * 62.2;
            let state = system(d, name);
            let (col, words) = match state {
                State::On => (self.white, self.grey),
                State::Off => (self.off, self.off),
                State::Fault => (self.warn, self.warn),
                State::Bad => (BLACK, BLACK),
            };
            match state {
                State::Fault => {
                    self.tile(x - 29.0, y - 36.0, 58.0, 80.0, 7.0, Some(self.warn_fill), Some((self.warn, 2.0)))
                }
                State::Bad => self.tile(x - 29.0, y - 36.0, 58.0, 80.0, 7.0, Some(self.red), None),
                _ => {}
            }
            self.icon(icon, x, y - 10.0, 36.0, col, 2.1);
            self.b(x, y + 24.0, name, 17.0, words, 'c');
            if state == State::On {
                self.fill(x - 16.0, y + 38.0, 32.0, 3.0, self.accent);
            }
        }
    }

    fn ship_page(&mut self) {
        let d = self.d();
        self.shield_ring(258.0, 298.0, 122.0, 128.0 * 1.35);
        let (words, col) = self.shield_words();
        let quiet = |c: Rgb, v: &Self| if c == v.white { v.grey } else { c };
        self.icon("shield", 434.0, 196.0, 34.0, quiet(col, self), 2.1);
        self.t(460.0, 196.0, "SHIELD", 20.0, self.grey, 'l');
        self.b(660.0, 196.0, &words, 56.0, col, 'r');
        let col = d.hull.map(|h| self.hull_color(h)).unwrap_or(self.off);
        self.icon("hull", 434.0, 268.0, 34.0, quiet(col, self), 2.1);
        self.t(460.0, 268.0, "HULL", 20.0, self.grey, 'l');
        self.b(660.0, 268.0, &percent(d.hull), 56.0, col, 'r');
        self.line(418.0, 314.0, 664.0, 314.0, self.faint, 2.0);
        self.bar(418.0, 348.0, 246.0, d.h2, "h2");
        self.bar(418.0, 398.0, 246.0, d.qt, "qt");
        if let Some(face) = self.face_down() {
            self.b(258.0, 441.0, &format!("{face} DOWN"), 18.0, self.red, 'c');
        }
        self.systems(502.0);
    }

    // ---- FIGHT ----

    fn guns(&mut self) {
        let d = self.d();
        let y = 184.0;
        let set = d.weapons.iter().any(|w| w.in_preset);
        let guns: Vec<bool> = d.weapons.iter().filter(|w| w.in_preset || !set).map(|w| w.ready).collect();
        self.t(112.0, y - 18.0, "GUNS", 20.0, self.grey, 'l');
        if guns.is_empty() {
            self.b(112.0, y + 20.0, "--", 50.0, self.off, 'l');
            return;
        }
        let ready = guns.iter().filter(|r| **r).count();
        let col = if ready == 0 { self.red } else { self.white };
        let w = self.b(112.0, y + 20.0, &format!("{ready}/{}", guns.len()), 50.0, col, 'l');
        self.t(112.0 + w + 12.0, y + 26.0, "READY", 24.0, self.grey, 'l');
        let n = guns.len().min(8);
        let step = if n > 4 { 290.0 / n as f64 } else { 74.0 };
        let wide = (step - 12.0).min(62.0);
        for (i, ready) in guns.iter().take(n).enumerate() {
            let x = 662.0 - 31.0 - (n - 1 - i) as f64 * step + (62.0 - wide) / 2.0 - 0.5;
            let (inside, col) = if *ready { (Some(self.lit), self.accent) } else { (None, self.off) };
            self.tile(x - wide / 2.0, y - 32.0, wide, 66.0, 7.0, inside, Some((col, 2.0)));
            self.icon("wpn", x, y, (wide - 6.0).min(38.0), col, 2.1);
        }
    }

    /// How many are left, of the most there have been.
    fn pips(&mut self, x: f64, y: f64, n: Option<u32>, most: u32, name: &str, icon: &str) {
        let col = match n {
            None => self.off,
            Some(0) => self.red,
            Some(1..=3) => self.warn,
            _ => self.white,
        };
        self.icon(icon, x + 16.0, y, 32.0, if col == self.white { self.grey } else { col }, 2.1);
        self.t(x + 42.0, y - 15.0, name, 18.0, self.grey, 'l');
        self.b(x + 268.0, y, &n.map(|n| n.to_string()).unwrap_or("--".into()), 44.0, col, 'r');
        let (n, most) = (n.unwrap_or(0), most.max(1));
        let shown = most.min(24);
        let step = 160.0 / shown as f64;
        for i in 0..shown {
            let have = i * most < n * shown;
            let lit = if col == self.white { self.accent } else { col };
            let wide = (step - 4.0).max(step * 0.6);
            self.fill(x + 42.0 + i as f64 * step, y + 2.0, wide, 14.0, if have { lit } else { self.faint });
        }
    }

    fn countermeasures(&mut self, y: f64) {
        let (d, most) = (self.d(), self.c.story.most);
        self.pips(106.0, y, d.decoys, most.0, "DECOY", "decoy");
        self.pips(392.0, y, d.noise, most.1, "NOISE", "noise");
    }

    fn standby(&mut self) {
        self.icon("wpn", 384.0, 262.0, 132.0, self.off, 1.4);
        self.line(322.0, 324.0, 446.0, 200.0, BLACK, 14.0);
        self.line(322.0, 324.0, 446.0, 200.0, self.off, 5.0);
        self.b(384.0, 370.0, "GUNS OFF", 58.0, self.white, 'c');
        self.t(384.0, 420.0, "Shields and guns stop in NAV mode.", 24.0, self.grey, 'c');
        self.t(384.0, 450.0, "For SCM, press NAV on FLY.", 24.0, self.grey, 'c');
        self.countermeasures(528.0);
    }

    fn fight(&mut self) {
        let d = self.d();
        self.guns();
        self.shield_ring(384.0, 364.0, 116.0, 128.0 * 1.25);
        let (words, col) = self.shield_words();
        self.t(182.0, 322.0, "SHIELD", 22.0, self.grey, 'c');
        self.fitted(182.0, 372.0, &words, 72.0, col, 'c', true, 154.0);
        self.t(586.0, 322.0, "HULL", 22.0, self.grey, 'c');
        let hull = d.hull.map(|h| self.hull_color(h)).unwrap_or(self.off);
        self.fitted(586.0, 372.0, &percent(d.hull), 72.0, hull, 'c', true, 154.0);
        if let Some(face) = self.face_down() {
            let face = face.trim_end_matches(" SHIELD");
            self.b(182.0, 415.0, &format!("{face} DOWN"), 19.0, self.red, 'c');
        }
        self.t(182.0, 444.0, "SPD", 20.0, self.grey, 'c');
        self.b(182.0, 474.0, &whole(d.speed), 34.0, self.white, 'c');
        self.t(586.0, 444.0, "G", 20.0, self.grey, 'c');
        let g = d.g.map(|g| format!("{:.1}", g.0)).unwrap_or("--".into());
        self.b(586.0, 474.0, &g, 34.0, self.white, 'c');
        self.countermeasures(536.0);
    }

    fn hangar(&mut self) {
        let c = self.c;
        let Some(st) = hangar_now(c) else {
            self.icon("timer", 384.0, 262.0, 110.0, self.off, 1.4);
            self.b(384.0, 370.0, "TIMER OFF", 58.0, self.white, 'c');
            self.t(384.0, 420.0, "The hangar timer is off in the settings.", 24.0, self.grey, 'c');
            return;
        };
        let soon = st.online && hangar::closing_soon(&st, util::f(&c.cfg, &["hangar", "closing_soon_min"], 30.0));
        self.t(384.0, 212.0, if st.online { "CLOSES IN" } else { "OPENS IN" }, 22.0, self.grey, 'c');
        let left = duration(st.remaining_s);
        self.fitted(384.0, 296.0, &left, 132.0, if soon { self.warn } else { self.white }, 'c', true, 540.0);
        for (i, light) in st.lights.iter().enumerate() {
            let x = 168.0 + i as f64 * 88.0;
            let (inside, edge) = match *light {
                "green" => (Some(self.accent), self.accent),
                "red" => (None, self.red),
                _ => (None, self.faint),
            };
            self.tile(x, 392.0, 76.0, 26.0, 6.0, inside, Some((edge, 3.0)));
        }
        let green = st.lights.iter().filter(|l| **l == "green").count();
        self.t(384.0, 452.0, &format!("{green} of {} lights green", st.lights.len()), 22.0, self.grey, 'c');
        self.line(150.0, 490.0, 618.0, 490.0, self.faint, 2.0);
        let (open_s, shut_s) = c.hangar.as_ref().map(|h| h.lengths()).unwrap_or((3900.0, 7200.0));
        let (name, opens) = if st.online { ("NEXT", st.next_change + shut_s) } else { ("OPEN", st.next_change) };
        self.t(150.0, 530.0, name, 22.0, self.grey, 'l');
        let when = hangar::window(opens, opens + open_s, c.clock_style());
        self.fitted(618.0, 530.0, &when, 34.0, self.white, 'r', true, 380.0);
    }

    /// Nothing from the game: say what's missing instead of showing empty instruments.
    fn waiting(&mut self) {
        let c = self.c;
        self.icon("ship", 384.0, 280.0, 150.0, self.off, 5.0);
        let state = self.d().game_state;
        let (big, small) = match state {
            Some("MAIN MENU") => ("MAIN MENU", "These pages start when you're in the game.".to_string()),
            Some("LOADING") => ("LOADING", "These pages start when you're in the game.".into()),
            Some(_) => ("NO SHIP", "Take a seat, and these pages start.".into()),
            None => ("NO SIGNAL", format!("Star Citizen's telemetry: {}", c.game_status().to_lowercase())),
        };
        self.b(384.0, 410.0, big, 58.0, self.white, 'c');
        self.fitted(384.0, 462.0, &small, 24.0, self.grey, 'c', false, 540.0);
    }
}

// ---- what each page says ----

/// (the moment's name, how it's known)
fn phase_of(c: &Core, leaf: Leaf) -> (String, String) {
    let d = c.tel();
    let m = c.story.moment;
    let attacked = c.story.attacked(c.t) && d.ship.is_some();
    let hit = || {
        let s = c.story.since_attack(c.t);
        if s < 3.0 {
            "right now".to_string()
        } else {
            format!("last hit {}", ago(s.max(5.0)))
        }
    };
    let say = |a: &str, b: &str| (a.to_string(), b.to_string());
    let (climbing, sinking) = (d.vsi.is_some_and(|v| v > 0.5), d.vsi.is_some_and(|v| v < -0.5));
    match leaf {
        Leaf::Height | Leaf::Flight if attacked => ("UNDER ATTACK".into(), hit()),
        Leaf::Height => match m {
            Moment::Parked if d.state_of("engines") == Some(false) => say("PARKED", "landed, engines off"),
            Moment::Parked => say("PARKED", "landed, engines on"),
            Moment::TakeOff => say("TAKE-OFF", if climbing { "gear down, climbing" } else { "gear is down" }),
            Moment::Landing => say("LANDING", if sinking { "gear down, sinking" } else { "gear is down" }),
            _ => say("HEIGHT", ""),
        },
        Leaf::Flight => {
            let gear = if story::gear_down(d) { "gear is down" } else { "gear up" };
            let mode = if nav(d) { "NAV mode" } else { "SCM mode" };
            ("CRUISE".into(), format!("{gear}, {mode}"))
        }
        Leaf::Jump => match d.jump.as_ref().map(|j| (j.state.as_str(), j.spool >= 0.99)) {
            Some(("TRAVELING", _)) => say("JUMPING", "in quantum travel"),
            Some(("ALIGNING", false)) => say("JUMP", "the drive is spooling"),
            Some(("ALIGNING", true)) => say("JUMP", "lining up"),
            Some(("COOLDOWN", _)) => say("JUMP", "the drive is cooling"),
            _ => say("JUMP", if nav(d) { "in NAV mode" } else { "needs NAV mode" }),
        },
        Leaf::Place => say(
            if m == Moment::Foot { "ON FOOT" } else { "PLACE" },
            if m == Moment::Foot { "out of the seat" } else { "" },
        ),
        Leaf::Body => say("YOU", if m == Moment::Foot { "out of the ship" } else { "in the seat" }),
        Leaf::Start => {
            say("COLD START", if d.state_of("engines") == Some(false) { "seated, engines off" } else { "engines on" })
        }
        Leaf::Systems => {
            if let Some(what) = damage(d) {
                return ("DAMAGED".into(), what);
            }
            if attacked {
                return ("UNDER ATTACK".into(), hit());
            }
            if let Some(s) = SYSTEMS.iter().find(|s| system(d, s.0) == State::Fault) {
                return ("CHECK IT".into(), format!("{} fault", s.2));
            }
            let off: Vec<&str> = SYSTEMS.iter().filter(|s| system(d, s.0) == State::Off).map(|s| s.0).collect();
            let by_mode = nav(d) && off.iter().all(|n| ["WPN", "SHLD", "EMIT"].contains(n));
            match off.len() {
                0 => say("ALL NORMAL", "9 systems on"),
                _ if by_mode => say("ALL NORMAL", "for NAV mode"),
                n => (format!("{} OF 9 ON", 9 - n), format!("{} off", off.join(", "))),
            }
        }
        Leaf::Guns => {
            if attacked {
                ("UNDER ATTACK".into(), hit())
            } else if nav(d) {
                say("STANDBY", "NAV mode")
            } else if d.state_of("weapons") == Some(false) {
                say("GUNS OFF", "they have no power")
            } else {
                say("READY", "SCM, guns powered")
            }
        }
        Leaf::Hangar => {
            say("EXEC HANGAR", if m == Moment::Foot || m == Moment::Parked { "no fight, so timers" } else { "" })
        }
    }
}

/// What the bottom line says now: what's wrong first, then what you just did, then the last thing that happened.
fn line_now(page: &ShipPage, c: &Core, view: View, leaf: Leaf) -> Line {
    let (d, st) = (c.tel(), &c.story);
    let seated = d.ship.is_some();
    if c.misl_alert && seated {
        let none = d.decoys == Some(0);
        let why = match view {
            _ if none => "Coming at you, and there are no decoys left",
            View::Fight => "Coming at you now",
            _ => "Launch a decoy, on FIGHT",
        };
        let e = Line::new(Level::Alert, "missile", "MISSILE", why);
        // on FIGHT it points at a button, which has to have a key
        let point = !none && (view != View::Fight || page.can_press("decoy"));
        return if point { e.press("DECOY", "decoy") } else { e };
    }
    // what a button just did, or is asking
    let (text, color, until) = &page.note;
    if c.t < *until {
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        if let Some((what, _)) = first.split_once("? PRESS AGAIN") {
            return Line::new(Level::Info, "info", format!("{what}?"), "Press it again to confirm");
        }
        if first.starts_with("NOT SENT") {
            return Line::new(Level::Warn, "warn", "NOT SENT", "Star Citizen isn't the window in front");
        }
        if !rest.is_empty() {
            let why =
                if rest == "NO KEY SET" { "It has no key yet: set one in the editor".into() } else { rest.to_string() };
            return Line::new(Level::Warn, "warn", first, why);
        }
        if color != "fg" {
            return Line::new(Level::Warn, "warn", first, "Nothing was sent");
        }
        let why = if page.waiting_for_answer(c) { "Sent, waiting for the ship" } else { "Done" };
        let why = if why == "Done" && !first.starts_with("STOPWATCH") { "Sent to Star Citizen" } else { why };
        return Line::new(Level::Info, "accept", first, why);
    }
    if engines_lost(d) {
        let e = Line::new(
            Level::Alert,
            "thr",
            "ENGINES OFF",
            if view == View::Ship { "They lost power: restart them" } else { "They lost power: restart them, on SHIP" },
        );
        return if view == View::Ship { e.press("ENGINES", "thr") } else { e };
    }
    if view == View::Fly && sinking(d) {
        let why = format!("{} m/s at {} m: slow the descent", whole(d.vsi.map(f64::abs)), whole(d.radar_alt));
        return Line::new(Level::Alert, "warn", "SINKING TOO FAST", why);
    }
    let last = st.last(view.who()).filter(|e| c.t >= e.at);
    // something serious that just happened
    if let Some(e) = last.filter(|e| e.level != Level::Calm && c.t - e.at < 8.0) {
        return Line::new(e.level, e.icon, e.title.as_str(), e.why.as_str());
    }
    if page.paused(c) && !page.binds.is_empty() {
        return Line::new(Level::Warn, "warn", "BUTTONS PAUSED", "Star Citizen isn't the window in front");
    }
    if page.fuel_warning.is_some() && seated && view != View::Fight {
        let title = if page.fuel_warning == Some("major") { "ALMOST NO FUEL" } else { "FUEL LOW" };
        return Line::new(Level::Warn, "h2", title, format!("Hydrogen is at {}: refuel soon", percent(d.h2)));
    }
    if d.live && matches!(leaf, Leaf::Body | Leaf::Place) {
        let low = |v: Option<f64>, at: f64| v.filter(|v| *v <= at);
        if let Some(v) = low(d.oxygen, 0.3) {
            return Line::new(Level::Alert, "air", "LOW AIR", format!("{} left: find air soon", percent(Some(v))));
        }
        if let Some(v) = low(d.water, 0.25) {
            return Line::new(Level::Warn, "water", "THIRSTY", format!("Water is at {}: drink soon", percent(Some(v))));
        }
        if let Some(v) = low(d.food, 0.25) {
            return Line::new(Level::Warn, "food", "HUNGRY", format!("Food is at {}: eat soon", percent(Some(v))));
        }
    }
    if leaf == Leaf::Jump && st.moment == Moment::Jump && d.state_of("shields") == Some(false) {
        return Line::new(Level::Info, "shield", "SHIELDS AND GUNS OFF", "Normal: they stop in NAV mode");
    }
    let fresh = last.filter(|e| c.t - e.at < 20.0);
    if fresh.is_none() && st.moment == Moment::Parked && d.state_of("engines") == Some(false) {
        if view == View::Fly {
            return Line::new(Level::Calm, "info", "READY TO LEAVE", "Start the engines on SHIP, then call ATC");
        }
        if view == View::Ship && d.doors_open == Some(true) {
            return Line::new(Level::Calm, "doors", "DOORS OPEN", "Close and lock them before you leave");
        }
    }
    match last {
        Some(e) => {
            let mut line = Line::new(Level::Calm, e.icon, e.title.as_str(), e.why.as_str());
            line.age = ago(c.t - e.at);
            line
        }
        None if leaf == Leaf::Hangar && d.crime.is_some() => {
            let n = d.crime.unwrap_or(0);
            let why = if n == 0 { "Nobody is looking for you" } else { "You're wanted: stay away from patrols" };
            Line::new(if n == 0 { Level::Calm } else { Level::Warn }, "star", format!("CRIMESTAT {n}"), why)
        }
        None => Line::new(Level::Calm, "info", "NOTHING NEW", "What the ship does, and why, shows here"),
    }
}

/// The one number in the bottom right corner: what this MFD doesn't show already.
fn corner_number(v: &V, view: View, leaf: Leaf) -> (&'static str, String, Rgb) {
    let d = v.d();
    let foot = v.c.story.moment == Moment::Foot;
    let low = |x: Option<f64>, at: f64| match x {
        None => v.off,
        Some(x) if x <= at => v.warn,
        _ => v.white,
    };
    match (view, leaf) {
        (View::Fly, _) if foot => ("heart", percent(d.health), low(d.health, 0.5)),
        (View::Fly, _) => {
            let (words, col) = v.shield_words();
            ("shield", words, col)
        }
        (View::Ship, _) if foot => ("star", d.crime.map(|n| n.to_string()).unwrap_or("--".into()), v.white),
        (View::Ship, Leaf::Start) => ("hull", percent(d.hull), low(d.hull, story::HULL_LOW)),
        (View::Ship, _) => {
            let boost = d.boost.and_then(|b| b.1);
            ("boost", percent(boost), low(boost, 0.4))
        }
        (View::Fight, Leaf::Hangar) => {
            let col = if d.crime.unwrap_or(0) > 0 { v.warn } else { v.white };
            ("star", d.crime.map(|n| n.to_string()).unwrap_or("--".into()), col)
        }
        (View::Fight, _) => ("h2", percent(d.h2), low(d.h2, 0.35)),
    }
}

/// The middle of a button's tile, and its side: L, R, T or B.
fn middle_of(c: &Core, id: &str) -> (f64, f64, char) {
    let lay = c.osb_layout();
    let inner = id.strip_prefix('i');
    let n: u32 = inner.unwrap_or(id).parse().unwrap_or(1);
    let (x, y, side) = if inner.is_some() { inner_edge_point(n, BASE, &lay) } else { osb_edge_point(n, BASE, &lay) };
    match side {
        'L' => (52.0, y, side),
        'R' => (BASE - 52.0, y, side),
        'T' => (x, 56.0, side),
        _ => (x, BASE - 56.0, side),
    }
}

/// Whether each side (left, top, right, bottom) has buttons, and whether it has some between its buttons: then there's
/// only room for icons.
fn sides(buttons: &[Button]) -> ([bool; 4], [bool; 4]) {
    let (mut used, mut tight) = ([false; 4], [false; 4]);
    for b in buttons {
        used[side_no(&b.id)] = true;
        tight[side_no(&b.id)] |= b.id.starts_with('i');
    }
    (used, tight)
}

fn side_no(id: &str) -> usize {
    let (n, each) = match id.strip_prefix('i') {
        Some(n) => (n, 4),
        None => (id, 5),
    };
    ((n.parse::<usize>().unwrap_or(1).max(1) - 1) / each).min(3)
}

/// The size of the square that tiles() places things on.
pub const SQUARE: f64 = BASE;

/// A button, its tile (x, y, width, height), and the room for its words, if they show.
type Tile = (Button, (f64, f64, f64, f64), Option<f64>);

/// Every button of a view, for the editor.
pub fn tiles(page: &ShipPage, c: &Core, view: View) -> Vec<Tile> {
    let buttons = page.buttons(c, view);
    let (_, tight) = sides(&buttons);
    buttons
        .into_iter()
        .map(|b| {
            let small = tight[side_no(&b.id)];
            let (w, h) = if small { SMALL } else { TILE };
            let (x, y, _) = middle_of(c, &b.id);
            let room = (!small && b.icon.is_some()).then_some(w + 6.0);
            (b, (x - w / 2.0, y - h / 2.0, w, h), room)
        })
        .collect()
}

/// The whole page.
pub fn draw(page: &ShipPage, c: &Core, s: &mut Surface, view: View) {
    let buttons = page.buttons(c, view);
    let (used, tight) = sides(&buttons);
    let mut v = V::new(c, s);
    for b in &buttons {
        let small = tight[side_no(&b.id)];
        if !(small && b.look == Look::Nothing) {
            v.button(b, small);
        }
    }
    let leaf = page.leaf(c, view);
    let d = c.tel();
    let small = corner_number(&v, view, leaf);
    v.corners(view, small);
    if c.story.moment == Moment::Waiting && leaf != Leaf::Hangar {
        v.waiting();
    } else {
        let (name, why) = phase_of(c, leaf);
        let why = if page.pinned() { "you chose this page: SYM goes on" } else { why.as_str() };
        v.phase(&name, why);
        match leaf {
            Leaf::Height => v.height(!used[2]),
            Leaf::Flight => v.flight(),
            Leaf::Jump => v.jump(),
            Leaf::Place => v.place(),
            Leaf::Systems => v.ship_page(),
            Leaf::Start => v.start(),
            Leaf::Body => v.body(),
            Leaf::Guns if nav(d) && !c.story.attacked(c.t) => v.standby(),
            Leaf::Guns => v.fight(),
            Leaf::Hangar => v.hangar(),
        }
    }
    v.event(&line_now(page, c, view, leaf));
    if d.ship.is_some() && (c.story.attacked(c.t) || (view == View::Ship && damage(d).is_some())) {
        v.frame();
    }
}
