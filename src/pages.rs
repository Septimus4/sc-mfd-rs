//! MFD pages. Each page draws into the visible square and declares its OSB labels.
//!
//! labels() returns {osb number: label}. OSB 18 shows MENU automatically unless the page uses it. A page changes the
//! shared state through the Core, and asks the App for anything that changes which page is up (Req).
use crate::canvas::{Rect, Rgb, Surface};
use crate::core::{Core, Label, Labels, Menu, PageId, Req};
use crate::hw::HwEvent;
use crate::keys::{self, Key};
use crate::render::{
    inner_edge_point, inner_lift, osb_edge_point, rnd, Col, Lay, Painter, BASE, BOX, DOUBLE, EDGE_LINE_PX, FILL,
    INVERSE,
};
use crate::story::Level;
use crate::telemetry::ShipData;
use crate::views::{Button, Leaf, Look, View};
use crate::{config, hangar, layout, styles, util, views, widgets};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// MENU's button (see App::press_osb). While a missile warning is up, on the pages where it would open MENU, it's MISL
/// CLR instead and clears the warning. It's never one of a panel's own buttons.
pub const MENU_OSB: u32 = 18;

/// Button -> "end" or "middle", for buttons drawn as a slider.
pub type Parts = BTreeMap<String, &'static str>;

pub trait Page {
    /// frame puts MENU on OSB 18
    fn menu_button(&self) -> bool {
        true
    }
    /// receives raw MFD events via on_raw()
    fn raw_input(&self) -> bool {
        false
    }
    /// raw events only, no normal button actions
    fn exclusive(&self) -> bool {
        false
    }
    /// draw even when the display is switched OFF
    fn force_on(&self) -> bool {
        false
    }
    /// something big is up that nothing may cover, such as the EJECT warning
    fn covered(&self, _c: &Core) -> bool {
        false
    }
    /// it draws its own button labels, clock and corners
    fn own_frame(&self) -> bool {
        false
    }
    /// upright mark at the screen edge beside each button label
    fn osb_ticks(&self) -> bool {
        true
    }
    /// never remembered as a profile's page
    fn transient(&self) -> bool {
        false
    }
    /// waiting for another press ("PRESS AGAIN" or a menu): popups must not cover it
    fn prompting(&self, _c: &Core) -> bool {
        false
    }
    /// menu to show on the popup panel
    fn menu(&self) -> Option<Menu> {
        None
    }
    fn labels(&self, _c: &Core) -> Labels {
        Labels::new()
    }
    /// Labels for the 16 inner buttons in the gaps between the green ones.
    fn inner_labels(&self, _c: &Core) -> Labels {
        Labels::new()
    }
    fn on_osb(&mut self, _c: &mut Core, _n: u32) {}
    fn on_inner(&mut self, _c: &mut Core, _i: u32) {}
    /// A button around the screen was let go.
    fn on_release(&mut self, _c: &mut Core) {}
    /// How to draw a "+" or "-" button.
    fn symbol_style(&self, c: &Core, _bid: &str) -> String {
        c.style["plus_minus"].as_str().unwrap_or("arrows").to_string()
    }
    fn slider_parts(&self, _c: &Core, _s: f64) -> Parts {
        Parts::new()
    }
    fn on_enter(&mut self, _c: &mut Core) {}
    fn on_leave(&mut self, _c: &mut Core) {}
    fn on_raw(&mut self, _c: &mut Core, _e: &HwEvent) {}
    fn update(&mut self, _c: &mut Core, _dt: f64) {}
    fn draw(&self, _c: &Core, _s: &mut Surface) {}
}

pub fn draw_title(c: &Core, s: &mut Surface, text: &str) {
    let w = s.w as f64;
    c.paint.text(s, text, (w / 2.0, w * 0.135), 26.0, "fg", "center", 0);
}

fn lab(text: &str) -> Label {
    Label::new(text)
}

// ---------------------------------------------------------------------------

/// A panel's name on up to two lines, so it fits beside a button.
pub fn wrap_name(text: &str, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_string();
    }
    let head: String = chars[..(width + 1).min(chars.len())].iter().collect();
    let take = |v: &[char]| -> String { v.iter().take(width).collect() };
    match head.rfind(' ') {
        Some(at) if at > 0 => {
            let at = head[..at].chars().count();
            format!("{}\n{}", chars[..at].iter().collect::<String>(), take(&chars[at + 1..]))
        }
        _ => format!("{}\n{}", take(&chars), take(&chars[width..])),
    }
}

const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

/// A date from a file as the MFD shows it: 2026-12-02 -> 2 DEC 2026. Nothing if it isn't one.
pub fn day_text(day: &str) -> String {
    let parts: Vec<Option<i64>> = day.split('-').map(|p| p.trim().parse().ok()).collect();
    match parts.as_slice() {
        [Some(y), Some(m), Some(d)] if (1..=12).contains(m) && (1..=31).contains(d) => {
            format!("{d} {} {y}", MONTHS[*m as usize - 1])
        }
        _ => String::new(),
    }
}

const GAME_LETTERS: usize = 22;

/// (words, color) for MENU's GAME row. running: is Star Citizen running (None = Windows can't say). status: how the
/// link to the game's telemetry is, in its own words.
pub fn game_text(running: Option<bool>, tel: &ShipData, status: &str) -> (String, &'static str) {
    if tel.live {
        let w = tel.ship.clone().unwrap_or_else(|| {
            if tel.on_foot == Some(true) {
                "ON FOOT".into()
            } else {
                tel.game_state.filter(|s| *s != "IN GAME").unwrap_or("RUNNING").into()
            }
        });
        return (w.chars().take(GAME_LETTERS).collect(), "fg");
    }
    if running == Some(false) || (running.is_none() && status == "WAITING FOR GAME") {
        return ("NOT RUNNING".into(), "dim");
    }
    if crate::sctelemetry::NEEDS_YOU.contains(&status) || status == "OFF" || status.starts_with("ERROR") {
        return ("NO SHIP DATA".into(), "warn");
    }
    ("WAITING FOR DATA".into(), "fg")
}

// ---------------------------------------------------------------------------

/// Press a panel to open it, or keep it down to put it on the switch position you're on.
pub struct MenuPage {
    exit_armed_until: f64,
    pressed: Option<(u32, String, f64)>,
    screen: usize,
    setup: Option<Vec<&'static str>>,
    setup_at: f64,
}

const MENU_ITEMS: [(u32, &str); 5] = [(3, "SHIP"), (11, "TEST"), (12, "CAL"), (13, "MAP"), (14, "EDITOR")];
const MENU_BOOK_ITEMS: [(u32, &str); 4] = [(11, "TEST"), (12, "CAL"), (13, "MAP"), (14, "EDITOR")];
const SETUP_EVERY_S: f64 = 3.0;
const SLOTS: u32 = 10;
const MORE: u32 = 10;
const MENU_HOLD_S: f64 = 0.8;

impl MenuPage {
    pub fn new() -> Self {
        MenuPage { exit_armed_until: -1.0, pressed: None, screen: 0, setup: None, setup_at: 0.0 }
    }

    fn items(c: &Core) -> &'static [(u32, &'static str)] {
        if c.book.is_none() {
            &MENU_ITEMS
        } else {
            &MENU_BOOK_ITEMS
        }
    }

    /// (button -> panel, how many screens it takes to show them all)
    fn slots(&self, c: &Core) -> (BTreeMap<u32, String>, usize) {
        let ids = c.book.as_ref().map(|b| b.ids()).unwrap_or_default();
        if ids.len() <= SLOTS as usize {
            return ((1..).zip(ids).collect(), 1);
        }
        let each = SLOTS as usize - 1;
        let screens = ids.len().div_ceil(each);
        let first = (self.screen % screens) * each;
        ((1..).zip(ids.into_iter().skip(first).take(each)).collect(), screens)
    }
}

impl Page for MenuPage {
    fn on_enter(&mut self, c: &mut Core) {
        self.exit_armed_until = -1.0;
        self.pressed = None;
        self.screen = 0;
        self.setup = c.setup_left();
        self.setup_at = c.t;
    }

    fn on_leave(&mut self, _c: &mut Core) {
        self.pressed = None;
    }

    fn labels(&self, c: &Core) -> Labels {
        let mut out: Labels = Self::items(c).iter().map(|(n, t)| (*n, lab(t))).collect();
        if let Some(book) = &c.book {
            let (slots, screens) = self.slots(c);
            for (n, pid) in &slots {
                let down = self.pressed.as_ref().map(|p| p.0 == *n).unwrap_or(false);
                out.insert(*n, Label::lit(wrap_name(&book.name(pid), 8), down != (Some(pid) == c.panel_id.as_ref())));
            }
            if screens > 1 {
                out.insert(MORE, lab(&format!("MORE\n{}/{}", self.screen % screens + 1, screens)));
            }
        }
        out.insert(15, if c.t < self.exit_armed_until { Label::full("EXIT\nCNFM", true, "warn") } else { lab("EXIT") });
        out.insert(18, Label::lit("MENU", true));
        out
    }

    fn on_osb(&mut self, c: &mut Core, n: u32) {
        if c.book.is_some() {
            let (slots, screens) = self.slots(c);
            if let Some(pid) = slots.get(&n) {
                self.pressed = Some((n, pid.clone(), c.t));
                c.osb_flash = (0, -1.0);
                return;
            }
            if n == MORE && screens > 1 {
                self.screen = (self.screen + 1) % screens;
                self.pressed = None;
                return;
            }
        }
        self.pressed = None;
        let item = Self::items(c).iter().find(|(k, _)| *k == n).map(|(_, v)| *v);
        if item == Some("EDITOR") {
            c.req.push(Req::OpenEditor);
        } else if let Some(page) = item.and_then(PageId::from_name) {
            c.req.push(Req::Goto(page));
        } else if n == 15 {
            if c.t < self.exit_armed_until {
                c.req.push(Req::Quit);
            } else {
                self.exit_armed_until = c.t + 3.0;
                c.sound_result = Some("armed");
            }
        } else if n == 18 && c.book.is_some() {
            c.req.push(Req::Goto(PageId::Ship));
        } else if n == 18 {
            if let Some(prev) = c.prev_page {
                c.req.push(Req::Goto(prev));
            }
        }
    }

    fn update(&mut self, c: &mut Core, _dt: f64) {
        if c.t - self.setup_at >= SETUP_EVERY_S {
            self.setup = c.setup_left();
            self.setup_at = c.t;
        }
        let Some((n, pid, since)) = self.pressed.clone() else { return };
        if !c.held.contains(&format!("osb{n}")) {
            self.pressed = None;
            c.req.push(Req::OpenPanel(pid));
        } else if c.t - since >= MENU_HOLD_S {
            self.pressed = None;
            c.req.push(Req::PutHere(pid));
        }
    }

    fn draw(&self, c: &Core, s: &mut Surface) {
        let p = &c.paint;
        let w = s.w as f64;
        p.text(s, "STAR CITIZEN MFD", (w / 2.0, w * 0.165), 26.0, "fg", "center", 0);
        p.text(s, &format!("V{}", env!("CARGO_PKG_VERSION")), (w / 2.0, w * 0.208), 18.0, "dim", "center", 0);
        type Row = (String, String, &'static str, Option<(String, &'static str)>);
        let mut switch: Vec<Row> = Vec::new();
        match &c.book {
            None => {
                let name = c.profile_cfg(c.profile)["name"].as_str().unwrap_or("").to_string();
                switch.push(("PROFILE".into(), format!("{} {name}", c.profile), "fg", None));
            }
            Some(book) => {
                for (position, ids) in &book.switch {
                    let more = if ids.len() > 1 { format!(" +{}", ids.len() - 1) } else { String::new() };
                    let cur = book.current.get(position).map(|id| book.name(id)).unwrap_or_default();
                    switch.push((
                        position.clone(),
                        cur + &more,
                        if *position == c.profile.to_string() { "fg" } else { "dim" },
                        None,
                    ));
                }
                p.text(
                    s,
                    &format!("PRESS TO OPEN\nHOLD TO PUT ON {}", c.profile),
                    (w / 2.0, w * 0.81),
                    20.0,
                    "dim",
                    "center",
                    0,
                );
            }
        }
        let running = c.game_watch.as_ref().and_then(|g| g.get().running);
        let (gt, gc) = game_text(running, c.tel(), &c.game_status());
        let mut about: Vec<Row> = vec![
            ("GAME".into(), gt, gc, None),
            (
                "MFD".into(),
                if c.hw.mfd.is_some() { "CONNECTED".into() } else { "NOT FOUND".into() },
                if c.hw.mfd.is_some() { "fg" } else { "warn" },
                None,
            ),
            ("DISPLAY".into(), format!("{}%", util::pyround(c.brt * 100.0)), "fg", None),
            ("LIGHTS".into(), if c.lights != 0 { format!("{}%", c.lights) } else { "OFF".into() }, "fg", None),
        ];
        let ships = &c.ship_list;
        if *ships.use_.lock().unwrap() {
            let made = day_text(&ships.ships.read().unwrap().made);
            let note = if !*ships.update.lock().unwrap() {
                Some(("UPDATES OFF".to_string(), "dim"))
            } else if ships.error.lock().unwrap().is_some() {
                Some(("UPDATE CHECK FAILED".to_string(), "warn"))
            } else {
                None
            };
            let found = !made.is_empty();
            about.push((
                "SHIP LIST".into(),
                if found { made } else { "NOT FOUND".into() },
                if found { "fg" } else { "warn" },
                note,
            ));
        }
        if let Some(setup) = self.setup.as_ref().filter(|s| !s.is_empty()) {
            let more = if setup.len() > 1 { format!("  +{} MORE", setup.len() - 1) } else { String::new() };
            about.push((
                "SETUP".into(),
                format!("{} TO DO", setup.len()),
                "warn",
                Some((setup[0].to_uppercase() + &more, "dim")),
            ));
        }
        if let Some(newer) = c.releases.st.0.lock().unwrap().newer.clone() {
            about.push((
                "UPDATE".into(),
                format!("V{newer} AVAILABLE"),
                "warn",
                Some(("GET IT FROM THE TRAY MENU ON YOUR PC".into(), "dim")),
            ));
        }
        let (mut y, gap) = (w * 0.275, w * 0.042);
        for rows in [switch, about] {
            for (key, value, color, note) in rows {
                let here = c.book.is_some() && key == c.profile.to_string();
                p.text(s, &key, (w * 0.28, y), 20.0, if here { "fg" } else { "dim" }, "midleft", 0);
                p.text(s, &value, (w * 0.72, y), 20.0, color, "midright", 0);
                y += gap;
                if let Some((t, col)) = note {
                    p.text(s, &t, (w * 0.72, y - gap * 0.3), 15.0, col, "midright", 0);
                    y += gap * 0.55;
                }
            }
            y += gap * 0.45;
        }
    }
}

// ---------------------------------------------------------------------------

/// Horizontal situation display, Hornet style.
pub struct HsiPage {
    scale_i: usize,
}

const HSI_SCALES: [f64; 5] = [5.0, 10.0, 20.0, 40.0, 80.0];

impl HsiPage {
    pub fn new() -> Self {
        HsiPage { scale_i: 3 }
    }
}

/// Altitude for display: metres below 10 km, kilometres above.
pub fn fmt_alt(m: Option<f64>) -> String {
    match m {
        None => "---".into(),
        Some(m) if m.abs() >= 10000.0 => format!("{:.1}KM", m / 1000.0),
        Some(m) => format!("{m:.0}M"),
    }
}

impl Page for HsiPage {
    fn labels(&self, _c: &Core) -> Labels {
        Labels::from([(2, lab(&format!("SCL\n{}", HSI_SCALES[self.scale_i])))])
    }
    fn on_osb(&mut self, _c: &mut Core, n: u32) {
        if n == 2 {
            self.scale_i = (self.scale_i + 1) % HSI_SCALES.len();
        }
    }
    fn draw(&self, c: &Core, s: &mut Surface) {
        let (p, t) = (&c.paint, c.tel());
        let w = s.w as f64;
        let (cx, cy, r) = (w / 2.0, w * 0.54, w * 0.315);
        let hdg = t.heading.unwrap_or(0.0);
        let polar = |deg: f64, rr: f64| {
            let a = (deg - hdg).to_radians();
            (cx + rr * a.sin(), cy - rr * a.cos())
        };
        for d in (0..360).step_by(5) {
            let ln = w * if d % 10 == 0 { 0.028 } else { 0.014 };
            p.line(
                s,
                polar(d as f64, r),
                polar(d as f64, r - ln),
                if d % 10 == 0 { p.color("info") } else { p.faint() },
                2.0,
            );
        }
        for d in (0..360).step_by(30) {
            let l = match d {
                0 => "N".to_string(),
                90 => "E".into(),
                180 => "S".into(),
                270 => "W".into(),
                _ => (d / 10).to_string(),
            };
            p.text(s, &l, polar(d as f64, r - w * 0.062), 24.0, "fg", "center", 0);
        }
        p.line(s, (cx, cy - r - w * 0.012), (cx, cy - r + w * 0.03), "accent", 4.0);
        p.text(
            s,
            &format!("{:03}", (util::pyround(hdg) as i64).rem_euclid(360)),
            (cx, cy - r - w * 0.02),
            28.0,
            "fg",
            "midbottom",
            BOX,
        );
        if let Some(b) = t.wp_bearing {
            p.arrow(s, polar(b, r * 0.45), polar(b, r - w * 0.075), w * 0.03, "accent", 3.0);
            p.line(s, polar(b + 180.0, r * 0.45), polar(b + 180.0, r - w * 0.075), "accent", 3.0);
            let scale = HSI_SCALES[self.scale_i];
            if let Some(range) = t.wp_range.filter(|r| *r <= scale) {
                p.circle(s, polar(b, r * 0.40 * range / scale), w * 0.014, "accent", 2.0);
            }
        }
        let u = w * 0.03;
        p.line(s, (cx, cy - u * 1.6), (cx, cy + u * 1.2), "fg", 3.0);
        p.line(s, (cx - u * 1.5, cy - u * 0.1), (cx + u * 1.5, cy - u * 0.1), "fg", 3.0);
        p.line(s, (cx - u * 0.6, cy + u * 1.1), (cx + u * 0.6, cy + u * 1.1), "fg", 3.0);
        let speed = t.speed.unwrap_or(0.0);
        let mut left = format!("GS {speed:3.0}");
        if t.altitude.is_some() {
            left += &format!("\nALT {}", fmt_alt(t.altitude));
        }
        p.text(s, &left, (w * 0.15, w * 0.11), 22.0, "fg", "topleft", 0);
        let right = if let (Some(name), Some(range)) = (&t.wp_name, t.wp_range) {
            let ttg = t.jump.as_ref().and_then(|j| j.eta).unwrap_or(range * 1000.0 / speed.max(1.0));
            let b = t.wp_bearing.map(|b| format!("{:03}\u{b0} ", (util::pyround(b) as i64).rem_euclid(360)));
            let name: String = name.chars().take(18).collect();
            let far = widgets::distance(range * 1000.0);
            format!("{name}\n{}{far}\nTTG {}", b.unwrap_or_default(), widgets::duration(ttg))
        } else {
            let mut r = t.vsi.map(|v| format!("VSI {v:+.0}")).unwrap_or_default();
            if let Some(g) = t.g {
                r += &format!("\nG {:.1}", g.0);
            }
            r
        };
        p.text(s, &right, (w * 0.85, w * 0.11), 22.0, "fg", "topright", 0);
    }
}

// ---------------------------------------------------------------------------

pub const SYS_ANNUN_ROWS: [&[&str]; 2] =
    [&["PWR", "WPN", "THR", "SHLD", "COOL"], &["QTM", "RADR", "PROX", "HIT", "MISL"]];
pub const POWER_ROWS: [&[&str]; 2] = [&["PWR", "THR", "WPN", "SHLD", "COOL"], &["RADR", "LIFE", "GRAV", "EMIT"]];
pub const IFCS_ROW: [&str; 5] = ["CPLD", "ESP", "GSAFE", "LIMIT", "PROX"];

pub fn power_style(t: &ShipData, n: &str) -> &'static str {
    match t.power.get(n) {
        Some(true) => "on",
        Some(false) => "alert",
        None => "off",
    }
}

/// Caution lights, power, flight assists, fuel and ship state.
pub struct SysPage;

impl SysPage {
    fn bar(c: &Core, s: &mut Surface, name: &str, v: Option<f64>, y: f64) {
        let p = &c.paint;
        let w = s.w as f64;
        let shift = |size: f64| p.cap_shift(p.px(size)) as f64;
        p.text(s, name, (w * 0.19, y - shift(20.0)), 20.0, "info", "midleft", 0);
        let color = match v {
            None => "dim",
            Some(v) if v > 0.3 => "fg",
            Some(v) if v > 0.15 => "warn",
            _ => "alert",
        };
        widgets::level_bar(p, s, (w * 0.32, w * 0.68), y, v, color);
        let text = v.map(|v| format!("{}%", util::pyround(v * 100.0))).unwrap_or_else(|| "--".into());
        p.text(s, &text, (w * 0.81, y - shift(26.0)), 26.0, color, "midright", 0);
    }
}

impl Page for SysPage {
    fn draw(&self, c: &Core, s: &mut Surface) {
        let (p, t) = (&c.paint, c.tel());
        let w = s.w as f64;
        let ship: String = t.ship.clone().unwrap_or_else(|| "NO SHIP".into()).chars().take(26).collect();
        p.text(s, &ship, (w / 2.0, w * 0.09), 24.0, if t.ship.is_some() { "fg" } else { "dim" }, "center", 0);
        if t.live && t.ship.is_none() {
            p.text(s, "NOT IN A SHIP", (w / 2.0, w * 0.42), 28.0, "dim", "center", 0);
            return;
        }
        for (r, row) in SYS_ANNUN_ROWS.iter().enumerate() {
            let items: Vec<_> =
                row.iter().map(|n| (n.to_string(), caution_style(t.annun.get(*n).map(|s| s.as_str()), n))).collect();
            word_row(c, s, &items, w * (0.165 + 0.058 * r as f64), 22.0, 0.62);
        }
        p.rule(s, (w * 0.18, w * 0.285), (w * 0.82, w * 0.285));
        p.text(s, "POWER", (w / 2.0, w * 0.285), 17.0, "info", "center", FILL);
        for (r, row) in POWER_ROWS.iter().enumerate() {
            let items: Vec<_> = row.iter().map(|n| (n.to_string(), power_style(t, n))).collect();
            word_row(c, s, &items, w * (0.33 + 0.052 * r as f64), 20.0, 0.62);
        }
        p.rule(s, (w * 0.18, w * 0.432), (w * 0.82, w * 0.432));
        p.text(s, "FLIGHT", (w / 2.0, w * 0.432), 17.0, "info", "center", FILL);
        let items: Vec<_> = IFCS_ROW
            .iter()
            .map(|n| (n.to_string(), if t.ifcs.get(*n).copied().unwrap_or(false) { "on" } else { "off" }))
            .collect();
        word_row(c, s, &items, w * 0.477, 20.0, 0.62);
        let bars =
            [("HULL", t.hull), ("SHLD", t.shield), ("H2", t.h2), ("QT", t.qt), ("BST", t.boost.and_then(|b| b.1))];
        for (i, (name, v)) in bars.into_iter().enumerate() {
            Self::bar(c, s, name, v, w * (0.537 + 0.044 * i as f64));
        }
        let dep = |v: &Option<String>| matches!(v.as_deref(), Some("DEPLOYED") | Some("DEPLOYING"));
        let gear = if t.transit_of("gear") {
            "minor_flash"
        } else if t.gear.as_deref() == Some("DEPLOYED") {
            "on"
        } else {
            "off"
        };
        let onoff = |b: bool| if b { "on" } else { "off" };
        let items = vec![
            ("LANDED".to_string(), onoff(t.landed == Some(true))),
            ("GEAR".to_string(), gear),
            ("VTOL".to_string(), onoff(dep(&t.vtol))),
            ("LIGHTS".to_string(), onoff(t.lights == Some(true))),
        ];
        word_row(c, s, &items, w * 0.768, 20.0, 0.62);
    }
}

// ---------------------------------------------------------------------------

/// Live view of every MFD button and axis, for checking the mapping.
pub struct TestPage {
    events: VecDeque<String>,
    axis_logged: HashMap<usize, f64>,
}

impl TestPage {
    pub fn new() -> Self {
        TestPage { events: VecDeque::new(), axis_logged: HashMap::new() }
    }
    fn log(&mut self, line: String) {
        self.events.push_front(line);
        self.events.truncate(5);
    }
}

impl Page for TestPage {
    fn raw_input(&self) -> bool {
        true
    }
    fn force_on(&self) -> bool {
        true
    }
    fn labels(&self, _c: &Core) -> Labels {
        Labels::from([(2, lab("HIT\nTEST")), (3, lab("MISL\nTEST"))])
    }
    fn on_osb(&mut self, c: &mut Core, n: u32) {
        if n == 2 {
            c.preview_alert("hit");
        } else if n == 3 {
            c.preview_alert("misl");
        }
    }
    fn on_raw(&mut self, c: &mut Core, e: &HwEvent) {
        match e {
            HwEvent::Button(b, down) => {
                let act = c.hw.button_action(*b).unwrap_or_else(|| "-".into());
                self.log(format!("BTN {:<3} {}  {}", b + 1, if *down { "DOWN" } else { "UP  " }, act.to_uppercase()));
            }
            HwEvent::Axis(a, v) if (v - self.axis_logged.get(a).copied().unwrap_or(9.0)).abs() > 0.15 => {
                self.axis_logged.insert(*a, *v);
                let m =
                    c.hw.axis_mapping(*a)
                        .and_then(|m| m["action"].as_str().map(|s| s.to_uppercase()))
                        .unwrap_or_else(|| "-".into());
                self.log(format!("AXIS {:<2} {v:+.2}  {m}", a + 1));
            }
            _ => {}
        }
    }
    fn draw(&self, c: &Core, s: &mut Surface) {
        let (p, hw) = (&c.paint, &c.hw);
        let w = s.w as f64;
        draw_title(c, s, "INPUT TEST");
        let Some(joy) = &hw.mfd else {
            p.text(
                s,
                "MFD NOT CONNECTED\n\nPLUG IN THE MFD'S OWN USB\nCABLE (THE DISPLAY CABLE\nONLY CARRIES VIDEO)",
                (w / 2.0, w * 0.42),
                22.0,
                "warn",
                "center",
                0,
            );
            let others: Vec<String> =
                hw.others.iter().take(5).map(|n| n.chars().take(30).collect::<String>().to_uppercase()).collect();
            if !others.is_empty() {
                p.text(
                    s,
                    &format!("OTHER CONTROLLERS:\n{}", others.join("\n")),
                    (w / 2.0, w * 0.70),
                    16.0,
                    "dim",
                    "center",
                    0,
                );
            }
            return;
        };
        let name: String = joy.name.chars().take(30).collect();
        p.text(
            s,
            &format!("{}\nVID {:04X}  PID {:04X}", name.to_uppercase(), joy.vid, joy.pid),
            (w / 2.0, w * 0.205),
            16.0,
            "dim",
            "center",
            0,
        );
        let n = joy.buttons;
        let cols = if n > 64 { 16 } else { 8 };
        let (x0, x1, y0) = (w * 0.15, w * 0.85, w * 0.26);
        let rows = n.div_ceil(cols).max(1);
        let cw = (x1 - x0) / cols as f64;
        let ch = (w * 0.042).min(w * 0.30 / rows as f64);
        let size = if cols == 16 { 13.0 } else { 15.0 };
        for b in 0..n {
            let (r, col) = (b / cols, b % cols);
            let cell = Rect::f(x0 + col as f64 * cw + 2.0, y0 + r as f64 * ch + 2.0, cw - 4.0, ch - 4.0);
            let mapped = hw.button_action(b).is_some();
            let center = (cell.centerx() as f64, cell.centery() as f64);
            if hw.held(b) {
                p.rect(s, cell, "fg", 0.0);
                p.text(s, &(b + 1).to_string(), center, size, Col::C((0, 0, 0)), "center", 0);
            } else {
                let col = if mapped { "fg" } else { "dim" };
                p.rect(s, cell, col, 1.0);
                p.text(s, &(b + 1).to_string(), center, size, col, "center", 0);
            }
        }
        let mut y = y0 + rows as f64 * ch + w * 0.02;
        let naxes = joy.axes.min(6);
        for a in 0..naxes {
            let col_x = if a % 2 == 0 { w * 0.15 } else { w * 0.52 };
            let yy = y + (a / 2) as f64 * w * 0.032;
            let v = hw.axis(a);
            let m = hw.axis_mapping(a).is_some();
            p.text(s, &format!("A{}", a + 1), (col_x, yy), 15.0, if m { "fg" } else { "dim" }, "midleft", 0);
            let bar = Rect::f(col_x + w * 0.05, yy - w * 0.008, w * 0.27, w * 0.016);
            p.rect(s, bar, "dim", 1.0);
            p.rect(
                s,
                Rect::f(
                    bar.x as f64 + bar.w as f64 * (v + 1.0) / 2.0 - 2.0,
                    bar.y as f64 - 2.0,
                    4.0,
                    bar.h as f64 + 4.0,
                ),
                "fg",
                0.0,
            );
        }
        y += naxes.div_ceil(2) as f64 * w * 0.032 + w * 0.02;
        for (i, line) in self.events.iter().enumerate() {
            p.text(
                s,
                line,
                (w * 0.15, y + i as f64 * w * 0.028),
                15.0,
                if i == 0 { "fg" } else { "dim" },
                "topleft",
                0,
            );
        }
    }
}

// ---------------------------------------------------------------------------

/// Line the drawing up with the bezel window and the physical buttons.
pub struct CalPage {
    step: i64,
    dirty: bool,
    saved: serde_json::Value,
}

const CAL_STEPS: [i64; 3] = [1, 4, 16];
/// osb -> (label, setting, which end, direction)
const NUDGE: [(u32, &str, &str, usize, f64); 8] = [
    (6, "<", "row", 0, -1.0),
    (7, ">", "row", 0, 1.0),
    (9, "<", "row", 1, -1.0),
    (10, ">", "row", 1, 1.0),
    (1, "UP", "col", 0, -1.0),
    (2, "DN", "col", 0, 1.0),
    (4, "UP", "col", 1, -1.0),
    (5, "DN", "col", 1, 1.0),
];
/// osb -> (label, dx, dy): move the whole picture
const PICTURE: [(u32, &str, i64, i64); 4] =
    [(11, "PIC\nUP", 0, -1), (12, "PIC\nDN", 0, 1), (16, "PIC>", 1, 0), (17, "PIC<", -1, 0)];
const FIXED: [(u32, &str); 6] = [(3, "RSET"), (13, "SAVE"), (14, "IN-"), (15, "IN+"), (19, "BIG"), (20, "SMAL")];

impl CalPage {
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn new() -> Self {
        CalPage { step: 4, dirty: false, saved: json!({}) }
    }

    fn current(c: &Core) -> serde_json::Value {
        json!({"viewport": c.cfg["display"]["viewport"], "row": c.cfg["osb"]["row"], "col": c.cfg["osb"]["col"], "inset": c.cfg["osb"]["inset"]})
    }

    fn set_viewport(c: &mut Core, x: i64, y: i64, size: i64) {
        let (pw, ph) = (c.panel_size.0 as i64, c.panel_size.1 as i64);
        let size = size.min(pw).min(ph).max(300);
        c.cfg["display"]["viewport"] = json!([x.min(pw - size).max(0), y.min(ph - size).max(0), size]);
    }
}

impl Page for CalPage {
    fn osb_ticks(&self) -> bool {
        false
    }
    fn on_enter(&mut self, c: &mut Core) {
        self.step = 4;
        self.dirty = false;
        self.saved = Self::current(c);
    }
    /// Leaving without SAVE puts the last saved calibration back.
    fn on_leave(&mut self, c: &mut Core) {
        if self.dirty {
            c.cfg["display"]["viewport"] = self.saved["viewport"].clone();
            for k in ["row", "col", "inset"] {
                c.cfg["osb"][k] = self.saved[k].clone();
            }
            self.dirty = false;
            c.popup_text("CHANGES DISCARDED", 1.5);
        }
    }
    fn labels(&self, _c: &Core) -> Labels {
        let mut out = Labels::new();
        for (n, l, ..) in NUDGE {
            out.insert(n, lab(l));
        }
        for (n, l, ..) in PICTURE {
            out.insert(n, lab(l));
        }
        for (n, l) in FIXED {
            out.insert(n, lab(l));
        }
        out.insert(8, lab(&format!("STEP {}", self.step)));
        if self.dirty {
            out.insert(13, Label::full("SAVE", true, "warn"));
            out.insert(18, Label::full("CNCL", false, "warn"));
        }
        out
    }
    fn on_osb(&mut self, c: &mut Core, n: u32) {
        let st = self.step;
        if n == 18 {
            c.req.push(Req::Goto(PageId::Menu));
            return;
        }
        if n == 8 {
            let i = CAL_STEPS.iter().position(|v| *v == self.step).unwrap_or(0);
            self.step = CAL_STEPS[(i + 1) % CAL_STEPS.len()];
            return;
        }
        if n == 13 {
            if !config::save_config_in(&c.folder, &c.cfg) {
                c.popup_text("COULDN'T SAVE IT\nTRY AGAIN", 2.5);
                return;
            }
            self.dirty = false;
            self.saved = Self::current(c);
            c.popup_text("CALIBRATION SAVED", 1.5);
            return;
        }
        let inset = util::f(&c.cfg, &["osb", "inset"], 0.0) as i64;
        if let Some((_, _, key, end, d)) = NUDGE.iter().find(|x| x.0 == n) {
            let lay = c.osb_layout();
            let mut ends = if *key == "row" { lay.0 } else { lay.1 };
            ends[*end] = ((ends[*end] + d * st as f64 / BASE).clamp(0.02, 0.98) * 10000.0).round() / 10000.0;
            if ends[1] - ends[0] < 0.2 {
                return;
            }
            c.cfg["osb"][*key] = json!(ends);
        } else if let Some((_, _, dx, dy)) = PICTURE.iter().find(|x| x.0 == n) {
            let (x, y, size) = c.viewport();
            Self::set_viewport(c, x as i64 + dx * st, y as i64 + dy * st, size as i64);
        } else if n == 19 || n == 20 {
            let (x, y, size) = c.viewport();
            let d = if n == 19 { st } else { -st };
            Self::set_viewport(c, x as i64 - d.div_euclid(2), y as i64 - d.div_euclid(2), size as i64 + d);
        } else if n == 14 {
            c.cfg["osb"]["inset"] = json!((inset - st).max(0));
        } else if n == 15 {
            c.cfg["osb"]["inset"] = json!((inset + st).min(120));
        } else if n == 3 {
            c.cfg["display"]["viewport"] = serde_json::Value::Null;
            let [_, row, col] = config::placing(c.panel_size.0 == c.panel_size.1);
            c.cfg["osb"]["row"] = row;
            c.cfg["osb"]["col"] = col;
            c.cfg["osb"]["inset"] = config::defaults()["osb"]["inset"].clone();
        } else {
            return;
        }
        self.dirty = true;
    }
    fn draw(&self, c: &Core, s: &mut Surface) {
        let p = &c.paint;
        let w = s.w as f64;
        let lay = c.osb_layout();
        p.rect(s, Rect::new(0, 0, s.w, s.w), "fg", 3.0);
        let (m, l) = (w / 2.0, w * 0.04);
        p.line(s, (m - l, m), (m + l, m), "fg", 2.0);
        p.line(s, (m, m - l), (m, m + l), "fg", 2.0);
        let outer: Vec<_> = (1..=20).map(|n| osb_edge_point(n, w, &lay)).collect();
        let inner: Vec<_> = (1..=16).map(|i| inner_edge_point(i, w, &lay)).collect();
        for (points, tl) in [(outer, w * 0.035), (inner, w * 0.015)] {
            for (x, y, side) in points {
                let end = match side {
                    'L' => (tl, y),
                    'R' => (w - tl, y),
                    'T' => (x, tl),
                    _ => (x, w - tl),
                };
                p.line(s, (x, y), end, "fg", 3.0);
            }
        }
        draw_title(c, s, "CALIBRATION");
        let steps = "1 PIC: MOVE THE PICTURE UNTIL THE\n  BORDER JUST TOUCHES THE BEZEL\n2 TOP ROW < >: PUT EACH END LABEL\n  NEXT TO ITS BUTTON\n3 LEFT SIDE UP/DN: SAME FOR THE\n  TOP AND BOTTOM ONES\n4 CHECK ALL FOUR SIDES, THEN SAVE";
        p.text(s, steps, (w * 0.22, w * 0.21), 15.0, "dim", "topleft", 0);
        let ([r0, r1], [c0, c1]) = lay;
        let (x, y, size) = c.viewport();
        let info = format!(
            "ROWS  {r0:.3} - {r1:.3}\nCOLS  {c0:.3} - {c1:.3}\nVIEW  X {x}  Y {y}  SIZE {size}\nINSET {}",
            c.cfg["osb"]["inset"]
        );
        p.text(s, &info, (w / 2.0, w * 0.60), 17.0, "fg", "midtop", 0);
        if self.dirty {
            p.text(s, "UNSAVED: SAVE TO KEEP, CNCL TO UNDO", (w / 2.0, w * 0.79), 17.0, "warn", "center", 0);
        }
    }
}

// ---------------------------------------------------------------------------

pub struct Bind {
    pub label: String,
    pub parsed: Option<Vec<Key>>,
    pub name: String,
    pub combo: String,
}

/// Buttons that send key presses to Star Citizen, with ship status in the middle. The buttons come from "sc_keys" in
/// config.json. A button is "4" (green) or "i4" (black, in a gap).
pub struct ShipPage {
    history: VecDeque<(f64, String, &'static str)>,
    /// big centre message: (text, color, until)
    pub note: (String, String, f64),
    pub next_fg: f64,
    pub fg_ok: bool,
    pub armed: (Option<String>, f64),
    pub hold: Option<(String, f64, bool)>,
    pub choosing: Option<(String, usize, f64)>,
    pub switched_on: HashMap<String, f64>,
    pub fuel_warning: Option<&'static str>,
    fuel_ship: Option<String>,
    fuel_seen: bool,
    fuel_low_since: Option<f64>,
    action_down: Option<(String, f64)>,
    pub binds: BTreeMap<String, Bind>,
    states: HashMap<String, Option<String>>,
    in_game: HashSet<String>,
    confirm: HashMap<String, &'static str>,
    ejects: HashSet<String>,
    holds: HashMap<String, String>,
    hold_alone: HashSet<String>,
    on_foot: HashSet<String>,
    choices: HashMap<String, Vec<(Vec<Key>, String)>>,
    unset: HashSet<String>,
    opens: HashMap<String, String>,
    actions: HashMap<String, &'static str>,
    normal: HashMap<String, String>,
    symbols: HashMap<String, String>,
    pub choose_s: f64,
    pub widgets: serde_json::Value,
    pub groups: Vec<(String, String)>,
    /// FLY, SHIP or FIGHT: the whole page is a view's (views.rs), not widgets
    pub view: Option<View>,
    /// the view's page you chose with SYM, or None while it follows the flight
    pin: Option<usize>,
    /// button -> the action it was made from
    presets: HashMap<String, String>,
    /// button -> (when its key was last sent, what its light said then), until the ship answers
    sent: HashMap<String, (f64, Option<bool>)>,
}

const FG_CHECK_S: f64 = 0.5;
/// How long a button waits for the ship to answer, and how long one without a light says its key went out.
const ANSWER_S: f64 = 4.0;
const SENT_S: f64 = 1.2;
const CONFIRM_S: f64 = 2.0;
const CONFIRM_MIN_S: f64 = 0.2;
const RESET_AFTER_S: f64 = 1.0;
const HOLD_AFTER_S: f64 = 0.5;
pub const SHIP_ANNUN_ROWS: [&[&str]; 2] = [&["PWR", "WPN", "THR", "SHLD", "COOL"], &["RADR", "PROX", "HIT", "MISL"]];
const FUEL_LOW: f64 = 0.20;
const FUEL_VERY_LOW: f64 = 0.10;
const FUEL_CLEAR: f64 = 0.23;
const FUEL_WAIT_S: f64 = 2.0;
const GROUP_LEVEL: f64 = 0.7;
pub const LIT: [&str; 4] = ["minor", "major", "minor_flash", "major_flash"];
/// (size of cautions, size of everything else, gap between rows), from roomiest to tightest
pub const ROW_LAYOUTS: [(f64, f64, f64); 4] =
    [(32.0, 30.0, 10.0), (30.0, 28.0, 6.0), (28.0, 26.0, 4.0), (24.0, 22.0, 3.0)];
pub const FEW_CAUTIONS: (f64, f64, f64) = (42.0, 30.0, 10.0);
const WARNING_SIZE: (f64, f64) = (0.62, 0.36);

/// Config key -> button: "4" -> "4" (green), "i4" -> "i4" (black, in a gap). None if unusable (18 is MENU).
pub fn button_id(key: &str) -> Option<String> {
    let key = key.trim().to_lowercase();
    let black = key.starts_with('i');
    let n: i64 = (if black { &key[1..] } else { &key[..] }).trim().parse().ok()?;
    if black {
        (1..=16).contains(&n).then(|| format!("i{n}"))
    } else {
        ((1..=20).contains(&n) && n != MENU_OSB as i64).then(|| n.to_string())
    }
}

fn is_color(c: &serde_json::Value) -> Option<Rgb> {
    let a = c.as_array().filter(|a| a.len() == 3)?;
    let v: Vec<u8> = a.iter().filter_map(|x| x.as_u64().filter(|v| *v <= 255).map(|v| v as u8)).collect();
    (v.len() == 3).then(|| (v[0], v[1], v[2]))
}

impl ShipPage {
    pub fn new(c: &mut Core) -> Self {
        let mut p = ShipPage {
            history: VecDeque::new(),
            note: (String::new(), "fg".into(), -1.0),
            next_fg: 0.0,
            fg_ok: false,
            armed: (None, -9.0),
            hold: None,
            choosing: None,
            switched_on: HashMap::new(),
            fuel_warning: None,
            fuel_ship: None,
            fuel_seen: false,
            fuel_low_since: None,
            action_down: None,
            binds: BTreeMap::new(),
            states: HashMap::new(),
            in_game: HashSet::new(),
            confirm: HashMap::new(),
            ejects: HashSet::new(),
            holds: HashMap::new(),
            hold_alone: HashSet::new(),
            on_foot: HashSet::new(),
            choices: HashMap::new(),
            unset: HashSet::new(),
            opens: HashMap::new(),
            actions: HashMap::new(),
            normal: HashMap::new(),
            symbols: HashMap::new(),
            choose_s: 1.0,
            widgets: layout::default(),
            groups: Vec::new(),
            view: None,
            pin: None,
            presets: HashMap::new(),
            sent: HashMap::new(),
        };
        p.load(c);
        p
    }

    /// Before showing a different panel: let go of held keys, and cancel anything that belongs to this one.
    pub fn forget(&mut self, c: &mut Core) {
        self.on_leave(c);
        self.note = (String::new(), "fg".into(), -1.0);
        self.switched_on.clear();
    }

    fn is_armed(&self, c: &Core, n: &str) -> bool {
        self.armed.0.as_deref() == Some(n) && c.t - self.armed.1 <= CONFIRM_S
    }

    pub fn load(&mut self, c: &mut Core) {
        self.binds.clear();
        self.states.clear();
        self.in_game.clear();
        self.confirm.clear();
        self.ejects.clear();
        self.holds.clear();
        self.hold_alone.clear();
        self.on_foot.clear();
        self.choices.clear();
        self.unset.clear();
        self.opens.clear();
        self.actions.clear();
        self.normal.clear();
        self.symbols.clear();
        self.presets.clear();
        self.sent.clear();
        let view = c.cfg["ship_page"]["view"].as_str().and_then(views::view);
        if view != self.view {
            self.pin = None;
        }
        self.view = view;
        c.paint.colors.retain(|k, _| !k.starts_with("button "));
        self.choose_s = c.cfg["sc_keys"]["choose_s"].as_f64().map(|v| v.clamp(0.3, 5.0)).unwrap_or(1.0);
        let buttons = c.cfg["sc_keys"]["buttons"].as_object().cloned().unwrap_or_default();
        let defaults = &config::defaults()["sc_keys"]["buttons"];
        for (k, b) in &buttons {
            let Some(n) = button_id(k).filter(|_| b.is_object()) else {
                log::warn!("SHIP page: ignoring button {k:?} (18 is MENU)");
                continue;
            };
            let text = |v: &serde_json::Value| match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            };
            let mut combos = vec![text(&b["keys"])];
            if let Some(list) = b["choices"].as_array().filter(|a| !a.is_empty()) {
                combos = list.iter().map(text).collect();
                if util::truthy(&b["confirm"]) || util::truthy(&b["hold"]) || util::truthy(&b["in_game"]) {
                    log::warn!("SHIP page button {k}: \"choices\" doesn't work with confirm, hold or in_game, so only the first one is used");
                    combos.truncate(1);
                }
            }
            let mut combo = combos[0].clone();
            if util::truthy(&b["confirm"]) {
                self.confirm.insert(n.clone(), if b["confirm"] == json!("off") { "off" } else { "always" });
            }
            if b["preset"] == json!("eject") || text(&b["name"]).trim().to_uppercase() == "EJECT" {
                self.ejects.insert(n.clone());
            }
            if util::truthy(&b["on_foot"]) {
                self.on_foot.insert(n.clone());
            }
            if util::truthy(&b["hold"]) {
                self.holds.insert(n.clone(), text(&b["hold"]).to_uppercase());
                if util::truthy(&b["hold_alone"]) {
                    self.hold_alone.insert(n.clone());
                }
            }
            if let Some(p) = b["preset"].as_str() {
                self.presets.insert(n.clone(), p.to_string());
            }
            if let Some(col) = is_color(&b["color"]) {
                let name = format!("button {n}");
                c.paint.colors.insert(name.clone(), col);
                let d = |v: u8| util::pyround(v as f64 * 0.55) as u8;
                c.paint.colors.insert(format!("{name}:dim"), (d(col.0), d(col.1), d(col.2)));
                self.normal.insert(n.clone(), name);
            }
            if let Some(sym) = b["symbol"].as_str().filter(|s| styles::is_choice("plus_minus", s)) {
                self.symbols.insert(n.clone(), sym.to_string());
            }
            let parsed: Option<Vec<Key>> = if b["action"] == json!("stopwatch") {
                self.actions.insert(n.clone(), "stopwatch");
                Some(vec![])
            } else if let Some(open) = b["open"].as_str() {
                self.opens.insert(n.clone(), open.to_string());
                Some(vec![])
            } else if util::truthy(&b["in_game"]) {
                self.in_game.insert(n.clone());
                Some(vec![])
            } else if !combos.iter().all(|c| !c.trim().is_empty()) {
                self.unset.insert(n.clone());
                None
            } else {
                match combos.iter().map(|c| keys::parse(c)).collect::<Result<Vec<_>, _>>() {
                    Ok(every) => {
                        if every.len() > 1 {
                            self.choices.insert(n.clone(), every.iter().cloned().zip(combos.iter().cloned()).collect());
                        }
                        Some(every[0].clone())
                    }
                    Err(e) => {
                        log::error!("SHIP page button {k}: {e}");
                        combo = combos.join(", ");
                        None
                    }
                }
            };
            let label = match &b["label"] {
                serde_json::Value::Null => "?".to_string(),
                v => text(v),
            };
            let state = match &b["state"] {
                serde_json::Value::Null => {
                    let d = &defaults[k.as_str()];
                    if d["keys"].as_str() == Some(combo.as_str()) {
                        d["state"].as_str().map(String::from)
                    } else {
                        None
                    }
                }
                v => v.as_str().map(String::from),
            };
            let name = match &b["name"] {
                serde_json::Value::Null => label.replace('\n', " "),
                v => text(v),
            }
            .to_uppercase();
            self.binds.insert(n.clone(), Bind { label, parsed, name, combo });
            self.states.insert(n, state);
        }
        let chosen = &c.cfg["ship_page"]["widgets"];
        self.widgets = if chosen.is_null() {
            layout::default()
        } else {
            layout::clean(chosen).unwrap_or_else(|e| {
                log::error!("SHIP page: the widgets can't be used, so it has the usual ones: {e}");
                layout::default()
            })
        };
        c.ship_widgets = self.widgets.clone();
        self.groups.clear();
        for pair in c.cfg["ship_page"]["groups"].as_array().cloned().unwrap_or_default() {
            let ids: Vec<Option<String>> = pair
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|x| {
                            button_id(&match x {
                                serde_json::Value::String(s) => s.clone(),
                                o => o.to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if ids.len() == 2 && ids.iter().all(|i| i.is_some()) {
                self.groups.push((ids[0].clone().unwrap(), ids[1].clone().unwrap()));
            } else {
                log::warn!("SHIP page: ignoring group {pair}");
            }
        }
    }

    /// Use changed settings straight away, without losing a prompt or menu that still makes sense.
    pub fn reload(&mut self, c: &mut Core) {
        self.end_hold(c);
        self.action_down = None;
        self.load(c);
        if !self.armed.0.as_ref().map(|a| self.confirm.contains_key(a)).unwrap_or(false) {
            self.armed = (None, -9.0);
        }
        if let Some(ch) = &mut self.choosing {
            match self.choices.get(&ch.0) {
                None => self.choosing = None,
                Some(list) => ch.1 = ch.1.min(list.len() - 1),
            }
        }
    }

    fn target(c: &Core) -> String {
        c.cfg["sc_keys"]["send_to"].as_str().unwrap_or("").to_string()
    }

    fn game_active(c: &Core) -> bool {
        let tgt = Self::target(c);
        tgt.is_empty() || c.foreground_exe() == tgt.to_lowercase()
    }

    /// The game isn't the window in front, so the buttons don't send anything: their labels and lights dim.
    pub fn paused(&self, c: &Core) -> bool {
        !Self::target(c).is_empty() && !self.fg_ok
    }

    /// True for a ship button while the game says you're on foot or in EVA. It's only dimmed: its key is still sent.
    fn needs_ship(&self, c: &Core, n: &str) -> bool {
        let tel = c.tel();
        !self.on_foot.contains(n)
            && !self.actions.contains_key(n)
            && !self.opens.contains_key(n)
            && tel.live
            && matches!(tel.locomotion.as_deref(), Some("ON_FOOT") | Some("EVA"))
    }

    /// The ship list says the ship you're in has no ejection seat. Only ever a hint.
    pub fn no_eject_seat(&self, c: &Core) -> bool {
        let tel = c.tel();
        tel.live && tel.ship.is_some() && tel.eject_seats == Some(0)
    }

    /// Every button's (label, lit, color).
    fn looks(&self, c: &Core) -> BTreeMap<String, Label> {
        let tel = c.tel();
        let mut out = BTreeMap::new();
        let blink = (c.t * 3.0).rem_euclid(1.0) < 0.55;
        for (n, b) in &self.binds {
            let key = self.states.get(n).cloned().flatten();
            let key = key.as_deref().filter(|k| !k.is_empty());
            let label = &b.label;
            if self.is_armed(c, n) {
                let l = if self.confirm.get(n) == Some(&"off") && !c.alerting() {
                    Label::full(label.as_str(), true, "prompt_fill")
                } else {
                    Label::full(label.as_str(), blink, "alert")
                };
                out.insert(n.clone(), l);
                continue;
            }
            if let Some(ch) = self.choosing.as_ref().filter(|ch| &ch.0 == n) {
                let color = if c.alerting() { "fg" } else { "prompt_fill" };
                out.insert(
                    n.clone(),
                    Label::full(format!("{}\n{}", label.split('\n').next().unwrap_or(""), ch.1 + 1), true, color),
                );
                continue;
            }
            if self.hold.as_ref().map(|h| &h.0 == n && h.2).unwrap_or(false) {
                out.insert(
                    n.clone(),
                    Label::full(label.as_str(), true, self.normal.get(n).map(|s| s.as_str()).unwrap_or("fg")),
                );
                continue;
            }
            if let Some(k) = key.filter(|k| tel.live && tel.transit_of(k)) {
                let _ = k;
                out.insert(n.clone(), Label::full(label.as_str(), blink, "warn"));
                continue;
            }
            if let Some(caution) = key.filter(|_| tel.live).and_then(|k| tel.caution_of(k)) {
                out.insert(n.clone(), Label::full(label.as_str(), caution == "lit", "warn"));
                continue;
            }
            let on = if self.actions.contains_key(n) {
                c.stopwatch.running()
            } else if let Some(o) = self.opens.get(n) {
                !o.is_empty() && Some(o) == c.panel_id.as_ref()
            } else {
                tel.live && key.and_then(|k| tel.state_of(k)).unwrap_or(false)
            };
            let mut color = self.normal.get(n).cloned().unwrap_or_else(|| "fg".into());
            if self.unset.contains(n) {
                color = "dim".into();
            } else if b.parsed.is_none() {
                color = "alert".into();
            } else if self.needs_ship(c, n) && !on {
                color = if self.normal.contains_key(n) { format!("{color}:dim") } else { "dim".into() };
            } else if self.ejects.contains(n) && self.no_eject_seat(c) {
                color = "dim".into();
            }
            out.insert(n.clone(), Label { text: label.clone(), boxed: on, color });
        }
        out
    }

    /// Is this button's system on? None = can't tell. It counts as on just after being switched on, because
    /// telemetry takes a moment to catch up.
    fn is_on(&self, c: &Core, n: &str) -> Option<bool> {
        if c.t - self.switched_on.get(n).copied().unwrap_or(-99.0) < CONFIRM_S {
            return Some(true);
        }
        let tel = c.tel();
        let key = self.states.get(n).cloned().flatten();
        key.filter(|k| tel.live && !k.is_empty()).and_then(|k| tel.state_of(&k))
    }

    fn press(&mut self, c: &mut Core, n: &str) {
        let Some(b) = self.binds.get(n) else { return };
        let (parsed, name, combo) = (b.parsed.clone(), b.name.clone(), b.combo.clone());
        let armed = self.is_armed(c, n);
        let first_press = self.armed.1;
        self.end_hold(c);
        if self.choosing.as_ref().map(|ch| ch.0 != n).unwrap_or(false) {
            self.choosing = None;
        }
        if !armed {
            self.armed = (None, -9.0);
        }
        self.action_down = None;
        if self.actions.contains_key(n) {
            self.toggle_stopwatch(c);
            self.action_down = Some((n.to_string(), c.t));
            return;
        }
        if let Some(open) = self.opens.get(n).cloned() {
            self.armed = (None, -9.0);
            self.choosing = None;
            c.req.push(Req::OpenPanel(open));
            return;
        }
        if self.in_game.contains(n) {
            return;
        }
        if self.unset.contains(n) {
            c.sound_result = Some("refused");
            self.say(c, &format!("{name}\nNO KEY SET"), "warn", 1.5);
            return;
        }
        let Some(parsed) = parsed else {
            c.sound_result = Some("refused");
            self.say(c, &format!("{name}\nUNKNOWN KEY {}", combo.to_uppercase()), "alert", 1.5);
            return;
        };
        if !Self::game_active(c) {
            c.sound_result = Some("refused");
            self.say(c, "NOT SENT - GAME NOT ACTIVE", "warn", 1.5);
            self.history.push_back((util::now(), format!("NOT SENT: {name}"), "warn"));
            self.trim_history();
            self.armed = (None, -9.0);
            self.choosing = None;
            return;
        }
        if self.choices.contains_key(n) {
            self.choose(c, n);
            return;
        }
        let confirm = self.confirm.get(n).copied();
        let on = if confirm == Some("off") { self.is_on(c, n) } else { None };
        if armed && confirm == Some("off") && on == Some(false) {
            self.armed = (None, -9.0);
            c.sound_result = Some("refused");
            self.say(c, &format!("{name} ALREADY OFF"), "warn", 1.5);
            return;
        }
        if confirm == Some("always") || (confirm == Some("off") && on != Some(false)) {
            if !armed {
                self.armed = (Some(n.to_string()), c.t);
                c.sound_result = Some("armed");
                let off = if on == Some(true) { " OFF" } else { "" };
                self.say(
                    c,
                    &format!("{name}{off}? PRESS AGAIN"),
                    if confirm == Some("off") { "prompt" } else { "alert" },
                    CONFIRM_S,
                );
                return;
            }
            if c.t - first_press < CONFIRM_MIN_S {
                return;
            }
            self.armed = (None, -9.0);
            c.sound_result = Some("confirm");
            self.switched_on.remove(n);
        } else if confirm == Some("off") {
            self.switched_on.insert(n.to_string(), c.t);
        }
        if self.hold_alone.contains(n) {
            self.hold = Some((n.to_string(), c.t, false));
            return;
        }
        self.await_answer(c, n);
        self.send(c, &parsed, &combo, &name);
        if confirm == Some("always") && self.ejects.contains(n) {
            c.eject_sent();
        }
        if self.holds.contains_key(n) {
            self.hold = Some((n.to_string(), c.t, false));
        }
    }

    fn trim_history(&mut self) {
        while self.history.len() > 8 {
            self.history.pop_front();
        }
    }

    /// Start or stop the stopwatch, and say so.
    pub fn toggle_stopwatch(&mut self, c: &mut Core) {
        self.armed = (None, -9.0);
        self.choosing = None;
        c.stopwatch.toggle();
        let text = if c.stopwatch.running() {
            "STOPWATCH STARTED".to_string()
        } else {
            format!("STOPWATCH {}", hangar::format_countdown(c.stopwatch.seconds()))
        };
        self.say(c, &text, "fg", 1.5);
    }

    /// Keys from one of the MFD's other controls (DAY/NGT, SYM, CONT or GAIN) that you've given keys to.
    pub fn send_own(&mut self, c: &mut Core, combo: &str, name: &str) {
        self.end_hold(c);
        self.armed = (None, -9.0);
        self.choosing = None;
        self.action_down = None;
        if combo.is_empty() {
            self.say(c, &format!("{name}\nNO KEY SET"), "warn", 1.5);
            return;
        }
        let Ok(parsed) = keys::parse(combo) else {
            self.say(c, &format!("{name}\nUNKNOWN KEY {}", combo.to_uppercase()), "alert", 1.5);
            return;
        };
        if !Self::game_active(c) {
            self.say(c, "NOT SENT - GAME NOT ACTIVE", "warn", 1.5);
            self.history.push_back((util::now(), format!("NOT SENT: {name}"), "warn"));
            self.trim_history();
            return;
        }
        self.send(c, &parsed, combo, name);
    }

    fn update_stopwatch(&mut self, c: &mut Core) {
        let Some((n, since)) = self.action_down.clone() else { return };
        if !Self::is_down(c, &n) {
            self.action_down = None;
        } else if c.t - since >= RESET_AFTER_S {
            c.stopwatch.reset();
            self.say(c, "STOPWATCH RESET", "fg", 1.5);
            self.action_down = None;
        }
    }

    /// Is this button still held down? (a mouse click in the preview window never counts as held)
    fn is_down(c: &Core, n: &str) -> bool {
        let key = match n.strip_prefix('i') {
            Some(i) => format!("inner{i}"),
            None => format!("osb{n}"),
        };
        c.held.contains(&key)
    }

    fn send(&mut self, c: &mut Core, parsed: &[Key], combo: &str, name: &str) {
        c.keys.send(parsed);
        log::info!("sent {combo} ({name})");
        self.say(c, name, "fg", 1.5);
        self.history.push_back((util::now(), format!("> {name}"), "fg"));
        self.trim_history();
    }

    /// This button's key is on its way: its light shows that until the ship answers.
    fn await_answer(&mut self, c: &Core, n: &str) {
        let key = self.states.get(n).cloned().flatten();
        let light = key.filter(|k| c.tel().live && !k.is_empty()).and_then(|k| c.tel().state_of(&k));
        // Flight ready only switches on, so it has nothing to say when it already is
        if light == Some(true) && self.presets.get(n).map(|p| p == "flight_ready").unwrap_or(false) {
            return;
        }
        self.sent.insert(n.to_string(), (c.t, light));
    }

    /// Is a button waiting for the ship to answer?
    pub fn waiting_for_answer(&self, c: &Core) -> bool {
        self.sent.values().any(|(at, was)| was.is_some() && c.t - at < ANSWER_S)
    }

    fn update_sent(&mut self, c: &mut Core) {
        if self.sent.is_empty() {
            return;
        }
        let mut silent = Vec::new();
        let (states, binds) = (&self.states, &self.binds);
        self.sent.retain(|n, (at, was)| {
            let since = c.t - *at;
            let tel = c.tel();
            let key = states.get(n).cloned().flatten().unwrap_or_default();
            match was {
                None => since < SENT_S,
                Some(_) if tel.transit_of(&key) || tel.state_of(&key) != *was => false,
                Some(_) if since < ANSWER_S => true,
                Some(_) => {
                    silent.extend(binds.get(n).map(|b| b.name.clone()));
                    false
                }
            }
        });
        if let Some(who) = self.view.map(|v| v.who()) {
            for name in silent {
                let why = format!("{name} was sent, but nothing changed");
                c.story.tell(c.t, Level::Warn, "warn", "NO ANSWER", &why, who);
            }
        }
    }

    /// The view's page to show: the one you chose, or the one for this moment.
    pub fn leaf(&self, c: &Core, view: View) -> Leaf {
        self.pin.and_then(|i| view.leaves().get(i).copied()).unwrap_or_else(|| view.leaf_now(c))
    }

    /// Has this panel a button for an action, with a key?
    pub fn can_press(&self, preset: &str) -> bool {
        self.presets.iter().any(|(n, p)| p == preset && self.binds.get(n).is_some_and(|b| b.parsed.is_some()))
    }

    pub fn pinned(&self) -> bool {
        self.pin.is_some()
    }

    /// SYM on a view: its next page, which stays until you come round to the one that follows the flight.
    pub fn turn_page(&mut self, c: &Core, by: i32) {
        let Some(view) = self.view else { return };
        let pages = view.leaves();
        let place = |l: Leaf| pages.iter().position(|p| *p == l).unwrap_or(0) as i32;
        let auto = place(view.leaf_now(c));
        let at = self.pin.map(|i| i as i32).unwrap_or(auto);
        let next = (at + by).rem_euclid(pages.len() as i32);
        self.pin = (next != auto).then_some(next as usize);
    }

    /// Every button of a view, and MENU, with what each one is telling you.
    pub fn buttons(&self, c: &Core, view: View) -> Vec<Button> {
        let tel = c.tel();
        let mut out = Vec::new();
        for (n, b) in &self.binds {
            let preset = self.presets.get(n).map(|p| p.as_str()).unwrap_or("");
            let key = self.states.get(n).and_then(|k| k.as_deref()).filter(|k| !k.is_empty());
            let state = key.filter(|_| tel.live).and_then(|k| tel.state_of(k));
            let mut caption = b.label.clone();
            if self.ejects.contains(n) {
                caption = format!("{caption} ×2");
            }
            let flash = |f: (u32, f64), id: &str| f.0.to_string() == id && c.t - f.1 < 0.15;
            let pressed = match n.strip_prefix('i') {
                Some(i) => flash(c.inner_flash, i),
                None => flash(c.osb_flash, n),
            };
            let look = if self.is_armed(c, n) {
                if self.confirm.get(n) == Some(&"always") {
                    Look::Danger
                } else {
                    Look::Next
                }
            } else if pressed {
                Look::Next
            } else if let Some(ch) = self.choosing.as_ref().filter(|ch| &ch.0 == n) {
                caption = format!("{} {}", caption.split(['\n', ' ']).next().unwrap_or(""), ch.1 + 1);
                Look::On
            } else if self.hold.as_ref().is_some_and(|h| &h.0 == n && h.2) {
                Look::On
            } else if self.actions.contains_key(n) {
                let (run, s) = (c.stopwatch.running(), c.stopwatch.seconds());
                if run || s > 0.0 {
                    caption = hangar::format_countdown(s);
                }
                if run {
                    Look::On
                } else {
                    Look::Ready
                }
            } else if let Some(open) = self.opens.get(n) {
                if !open.is_empty() && Some(open) == c.panel_id.as_ref() {
                    Look::On
                } else {
                    Look::Ready
                }
            } else if self.needs_ship(c, n) && !self.in_game.contains(n) && !self.ejects.contains(n) {
                Look::Nothing
            } else if key.is_some_and(|k| tel.live && tel.transit_of(k)) {
                Look::Moving(None)
            } else if self.sent.contains_key(n) {
                Look::Sent
            } else {
                let look = self.look_now(c, view, preset, state, key.is_some());
                // without a key it still shows what the ship says, but there's nothing to press
                let no_key = self.unset.contains(n) || (b.parsed.is_none() && !self.in_game.contains(n));
                if no_key && matches!(look, Look::Ready | Look::Next) {
                    Look::Off
                } else {
                    look
                }
            };
            out.push(Button { id: n.clone(), icon: views::icon_of(preset), caption, look });
        }
        let menu = Button { id: "18".into(), icon: Some("menu"), caption: "MENU".into(), look: Look::Off };
        out.push(if c.misl_alert {
            Button { icon: Some("missile"), caption: "CLEAR".into(), look: Look::Warn, ..menu }
        } else {
            menu
        });
        out
    }

    /// A button at rest: lit, off, or the one to press now.
    fn look_now(&self, c: &Core, view: View, preset: &str, state: Option<bool>, has_light: bool) -> Look {
        let tel = c.tel();
        match preset {
            "decoy" if c.misl_alert => return Look::Next,
            "thrusters" if views::engines_lost(tel) => return Look::Next,
            "flight_ready" if state == Some(false) && self.leaf(c, view) == Leaf::Start => return Look::Next,
            "quantum" => {
                let j = tel.jump.as_ref().filter(|_| tel.live);
                match j.map(|j| j.state.as_str()) {
                    Some("ALIGNING") => return Look::Moving(j.map(|j| (j.spool + j.calibration) / 2.0)),
                    Some("TRAVELING") => return Look::On,
                    _ => {}
                }
            }
            "eject" if self.no_eject_seat(c) => return Look::Off,
            _ => {}
        }
        match state {
            Some(true) => Look::On,
            Some(false) => Look::Off,
            None if has_light => Look::Off,
            None => Look::Ready,
        }
    }

    fn choose(&mut self, c: &mut Core, n: &str) {
        match &mut self.choosing {
            None => {
                self.choosing = Some((n.to_string(), 0, self.choose_s));
                self.note = (String::new(), "fg".into(), -1.0);
                c.popup = None;
            }
            Some(ch) => {
                ch.1 = (ch.1 + 1) % self.choices[n].len();
                ch.2 = self.choose_s;
            }
        }
    }

    fn send_choice(&mut self, c: &mut Core) {
        let Some((n, i, _)) = self.choosing.take() else { return };
        let (parsed, combo) = self.choices[&n][i].clone();
        let name = format!("{} {}", self.binds[&n].name, i + 1);
        if Self::game_active(c) {
            self.send(c, &parsed, &combo, &name);
            c.sounds.play("confirm");
        } else {
            c.sounds.play("refused");
            self.say(c, "NOT SENT - GAME NOT ACTIVE", "warn", 1.5);
            self.history.push_back((util::now(), format!("NOT SENT: {name}"), "warn"));
            self.trim_history();
        }
    }

    fn update_hold(&mut self, c: &mut Core) {
        let Some((n, since, holding)) = self.hold.clone() else { return };
        if !Self::is_down(c, &n) {
            if !holding && self.hold_alone.contains(&n) && Self::game_active(c) {
                let b = &self.binds[&n];
                let (parsed, combo, name) = (b.parsed.clone().unwrap_or_default(), b.combo.clone(), b.name.clone());
                self.hold = None;
                self.await_answer(c, &n);
                self.send(c, &parsed, &combo, &name);
                return;
            }
            self.end_hold(c);
        } else if holding {
            let text = self.holds.get(&n).cloned().unwrap_or_default();
            c.popup_text(&text, 0.3);
        } else if c.t - since >= HOLD_AFTER_S {
            if !Self::game_active(c) {
                self.end_hold(c);
                return;
            }
            let parsed = self.binds[&n].parsed.clone().unwrap_or_default();
            let tgt = Self::target(c).to_lowercase();
            let ok: Box<dyn Fn() -> bool + Send> = Box::new(move || tgt.is_empty() || keys::foreground_exe() == tgt);
            c.keys.hold(&parsed, Some(ok));
            let text = self.holds.get(&n).cloned().unwrap_or_default();
            log::info!("holding {} ({text})", self.binds[&n].combo);
            self.say(c, &text, "fg", 1.5);
            c.popup_text(&text, 0.3);
            if let Some(h) = &mut self.hold {
                h.2 = true;
            }
        }
    }

    fn end_hold(&mut self, c: &mut Core) {
        if let Some((_, _, holding)) = self.hold.take() {
            if holding {
                c.keys.release();
            }
        }
    }

    fn say(&mut self, c: &mut Core, text: &str, color: &str, secs: f64) {
        self.note = (text.to_string(), color.to_string(), c.t + secs);
        c.popup = None;
    }

    /// Holding, prompting, or a button still down: an automatic panel change waits.
    pub fn busy(&self) -> bool {
        self.hold.is_some() || self.action_down.is_some()
    }

    /// Is the big warning up, for a button that always needs a second press, such as EJECT?
    pub fn warning_up(&self, c: &Core) -> bool {
        match &self.armed.0 {
            Some(n) => self.is_armed(c, n) && self.confirm.get(n) == Some(&"always") && c.t < self.note.2,
            None => false,
        }
    }

    /// EJECT? PRESS AGAIN, big, with a warning sign, on a solid panel in the middle of the screen.
    fn draw_warning(&self, c: &Core, s: &mut Surface) {
        let p = &c.paint;
        let w = s.w as f64;
        let red = p.color("alert");
        let mut bx = Rect::new(0, 0, rnd(w * WARNING_SIZE.0), rnd(w * WARNING_SIZE.1));
        bx.set_center((rnd(w / 2.0), rnd(w * 0.445)));
        p.tile(s, bx, Col::C((0, 0, 0)), 0, 10.0);
        p.tile(s, bx, red, 2, 10.0);
        let (cx, top, h) = (w / 2.0, (bx.top() + p.px(20.0)) as f64, p.px(62.0) as f64);
        let half = h * 0.6;
        s.draw_polygon(red, &[(cx, top), (cx + half, top + h), (cx - half, top + h)], p.px(4.0));
        let bang = Rect::new(0, 0, p.px(6.0), rnd(h * 0.38)).anchored("midtop", (rnd(cx), rnd(top + h * 0.34)));
        s.fill(red, bang);
        let dot = Rect::new(0, 0, p.px(6.0), p.px(6.0))
            .anchored("midtop", (rnd(cx), rnd(bang.bottom() as f64 + p.px(5.0) as f64)));
        s.fill(red, dot);
        let word = Rect::new(0, 0, bx.w - p.px(48.0), p.px(84.0))
            .anchored("midtop", (bx.centerx(), rnd(top + h + p.px(16.0) as f64)));
        let name = self.armed.0.as_ref().and_then(|n| self.binds.get(n)).map(|b| b.name.clone()).unwrap_or_default();
        let (text, size) = self.warning_text(p, &name, word.w - p.px(32.0), word.h - p.px(10.0));
        p.tile(s, word, styles::shade(red, 0.2), 0, 6.0);
        p.tile(s, word, red, 2, 6.0);
        let lift = if text.contains('\n') { 0 } else { p.cap_shift(p.px(size)) };
        p.text(s, &text, (word.centerx() as f64, (word.centery() - lift) as f64), size, red, "center", 0);
        let (mut again, mut size) = ("PRESS AGAIN", 26.0);
        if self.armed.0.as_ref().map(|n| self.ejects.contains(n)).unwrap_or(false) && self.no_eject_seat(c) {
            again = "NO SEAT LISTED - PRESS AGAIN";
            while size > 16.0 && p.measure(again, size).0 > bx.w - p.px(40.0) {
                size -= 1.0;
            }
        }
        p.text(
            s,
            again,
            (bx.centerx() as f64, (bx.bottom() - p.px(30.0) - p.cap_shift(p.px(size))) as f64),
            size,
            red,
            "center",
            0,
        );
        let left = ((self.note.2 - c.t) / CONFIRM_S).clamp(0.0, 1.0);
        let bar = Rect::new(0, 0, rnd((bx.w - p.px(48.0)) as f64 * left), p.px(4.0))
            .anchored("midbottom", (bx.centerx(), bx.bottom() - p.px(10.0)));
        if bar.w > 0 {
            s.fill(red, bar);
        }
    }

    /// (text, size) for the big warning: as big as fits, then on two lines, and cut short only if it has to be.
    fn warning_text(&self, p: &Painter, name: &str, room: i32, tall: i32) -> (String, f64) {
        let mut text = format!("{name}?");
        let mut size = 54.0;
        while size > 30.0 && p.measure(&text, size).0 > room {
            size -= 2.0;
        }
        if p.measure(&text, size).0 > room && text.contains(' ') {
            let words: Vec<&str> = text.split_whitespace().collect();
            let cut = (1..words.len())
                .min_by_key(|i| (words[..*i].join(" ").len() as i64 - words[*i..].join(" ").len() as i64).abs())
                .unwrap_or(1);
            text = format!("{}\n{}", words[..cut].join(" "), words[cut..].join(" "));
            while size > 22.0 && (p.measure(&text, size).0 > room || p.measure(&text, size).1 > tall) {
                size -= 2.0;
            }
        }
        while p.measure(&text, size).0 > room && text.replace('\n', "").chars().count() > 2 {
            let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
            let longest = (0..lines.len()).max_by_key(|i| p.measure(&lines[*i], size).0).unwrap_or(0);
            let l = &lines[longest];
            let q = l.ends_with('?');
            let mut base: Vec<char> = l.trim_end_matches('?').chars().collect();
            base.pop();
            lines[longest] = base.into_iter().collect::<String>() + if q { "?" } else { "" };
            text = lines.join("\n");
        }
        (text, size)
    }

    fn update_fuel(&mut self, c: &Core) {
        let tel = c.tel();
        if tel.ship != self.fuel_ship {
            self.fuel_ship = tel.ship.clone();
            self.fuel_seen = false;
            self.fuel_low_since = None;
            self.fuel_warning = None;
        }
        let h2 = tel.h2.filter(|h| tel.live && tel.ship.is_some() && h.is_finite());
        if h2.map(|h| h > 0.0).unwrap_or(false) {
            self.fuel_seen = true;
        }
        match h2 {
            Some(h) if self.fuel_seen && h <= FUEL_CLEAR && !(h > FUEL_LOW && self.fuel_warning.is_none()) => {
                let since = *self.fuel_low_since.get_or_insert(c.t);
                if self.fuel_warning.is_some() || c.t - since >= FUEL_WAIT_S {
                    self.fuel_warning = Some(if h <= FUEL_VERY_LOW { "major" } else { "minor" });
                }
            }
            _ => {
                self.fuel_low_since = None;
                if h2.map(|h| h > FUEL_CLEAR).unwrap_or(true) || !self.fuel_seen {
                    self.fuel_warning = None;
                }
            }
        }
    }

    /// Join the marks of buttons that belong together with a thin line near the screen edge.
    fn draw_groups(&self, c: &Core, s: &mut Surface) {
        let style = c.style["groups"].as_str().unwrap_or("edge_line");
        if style != "edge_line" {
            draw_groups(self, c, s, style);
            return;
        }
        let (w, lay) = (s.w as f64, c.osb_layout());
        for (a, b) in &self.groups {
            let (x0, y0, side) = styles::edge_point(a, w, &lay);
            let (x1, y1, other) = styles::edge_point(b, w, &lay);
            if side == other && (side == 'L' || side == 'R') {
                self.draw_edge_line(c, s, y0, y1, x0, side);
            } else if side == other {
                self.draw_edge_line(c, s, x0, x1, y0, side);
            }
        }
    }

    /// A line from a0 to a1 along a side, near the edge at cc (x for the left and right, y for the top and bottom).
    pub fn draw_edge_line(&self, c: &Core, s: &mut Surface, a0: f64, a1: f64, cc: f64, side: char) {
        let p = &c.paint;
        let d = p.color("dim");
        let color =
            ((d.0 as f64 * GROUP_LEVEL) as u8, (d.1 as f64 * GROUP_LEVEL) as u8, (d.2 as f64 * GROUP_LEVEL) as u8);
        let (w, end) = (p.px(1.0), p.px(EDGE_LINE_PX));
        let (low, high) = (rnd(a0.min(a1)), rnd(a0.max(a1)));
        let near = if side == 'L' || side == 'T' { rnd(cc) + end - w } else { rnd(cc) - end };
        if side == 'L' || side == 'R' {
            s.fill(color, Rect::new(near, low - 1, w, high - low + 2));
        } else {
            s.fill(color, Rect::new(low - 1, near, high - low + 2, w));
        }
    }

    pub fn widgets_in(&self, area: &str) -> bool {
        self.widgets[area].as_array().map(|a| !a.is_empty()).unwrap_or(false)
    }
}

impl Page for ShipPage {
    fn covered(&self, c: &Core) -> bool {
        self.warning_up(c)
    }

    fn on_leave(&mut self, c: &mut Core) {
        self.armed = (None, -9.0);
        self.choosing = None;
        self.action_down = None;
        self.end_hold(c);
    }

    fn labels(&self, c: &Core) -> Labels {
        self.looks(c).into_iter().filter_map(|(n, l)| n.parse::<u32>().ok().map(|n| (n, l))).collect()
    }

    fn inner_labels(&self, c: &Core) -> Labels {
        self.looks(c)
            .into_iter()
            .filter_map(|(n, l)| n.strip_prefix('i').and_then(|i| i.parse::<u32>().ok()).map(|i| (i, l)))
            .collect()
    }

    fn on_osb(&mut self, c: &mut Core, n: u32) {
        self.press(c, &n.to_string());
    }

    fn on_inner(&mut self, c: &mut Core, i: u32) {
        self.press(c, &format!("i{i}"));
    }

    fn on_release(&mut self, c: &mut Core) {
        if self.hold.is_some() {
            self.update_hold(c);
        }
    }

    fn symbol_style(&self, c: &Core, bid: &str) -> String {
        self.symbols.get(bid).cloned().unwrap_or_else(|| c.style["plus_minus"].as_str().unwrap_or("arrows").to_string())
    }

    fn slider_parts(&self, c: &Core, s: f64) -> Parts {
        slider_parts(self, c, s, &c.osb_layout())
    }

    fn menu(&self) -> Option<Menu> {
        let (n, i, left) = self.choosing.as_ref()?;
        let k = self.choices.get(n)?.len();
        Some((self.binds[n].name.clone(), (1..=k).map(|v| v.to_string()).collect(), *i, left / self.choose_s))
    }

    fn prompting(&self, c: &Core) -> bool {
        self.choosing.is_some()
            || (self.armed.0.as_ref().map(|n| self.is_armed(c, n)).unwrap_or(false) && c.t < self.note.2)
    }

    fn update(&mut self, c: &mut Core, dt: f64) {
        if self.hold.is_some() {
            self.update_hold(c);
        }
        if self.action_down.is_some() {
            self.update_stopwatch(c);
        }
        if let Some(ch) = &mut self.choosing {
            ch.2 -= dt.min(0.1);
            if ch.2 <= 0.0 {
                self.send_choice(c);
            }
        }
        if c.t >= self.next_fg {
            self.next_fg = c.t + FG_CHECK_S;
            self.fg_ok = Self::game_active(c);
        }
        self.update_fuel(c);
        self.update_sent(c);
        c.ship_paused = self.paused(c);
    }

    fn own_frame(&self) -> bool {
        self.view.is_some()
    }

    fn draw(&self, c: &Core, s: &mut Surface) {
        if let Some(view) = self.view {
            views::draw(self, c, s, view);
            if self.warning_up(c) {
                self.draw_warning(c, s);
            }
            return;
        }
        let p = &c.paint;
        let w = s.w as f64;
        let gl = c.gl_state();
        self.draw_groups(c, s);
        widgets::draw_area(self, c, s, gl.as_ref(), "top");
        if self.widgets_in("top") {
            p.rule(s, (w * 0.18, w * 0.26), (w * 0.82, w * 0.26));
        }
        widgets::draw_area(self, c, s, gl.as_ref(), "middle");
        if self.binds.is_empty() && !layout::AREA_NAMES.iter().any(|a| self.widgets_in(a)) {
            let name = c.cfg["ship_page"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("PANEL");
            p.text(s, name, (w / 2.0, w * 0.40), 34.0, "dim", "center", 0);
            p.text(s, "EMPTY PANEL", (w / 2.0, w * 0.46), 20.0, "dim", "center", 0);
        }
        let (text, color, until) = &self.note;
        let color = if color == "prompt" && c.alerting() { "alert" } else { color.as_str() };
        if self.warning_up(c) {
            self.draw_warning(c, s);
        } else if c.t < *until && !c.popup_showing() {
            p.text(s, text, (w / 2.0, w * 0.61), 28.0, color, "center", FILL | BOX);
        }
        if self.widgets_in("bottom") {
            p.rule(s, (w * 0.18, w * 0.655), (w * 0.82, w * 0.655));
        }
        if !self.binds.is_empty() && !Self::target(c).is_empty() && !self.fg_ok {
            p.text(s, "BUTTONS PAUSED: GAME NOT ACTIVE", (w / 2.0, w * 0.655), 18.0, "warn", "center", FILL);
        }
        widgets::draw_area(self, c, s, gl.as_ref(), "bottom");
    }
}

// ---- groups in the other styles ----

/// Each group: (side, where its edge is, [(where along the side, button), ...] in order).
pub fn members(page: &ShipPage, s: f64, lay: &Lay) -> Vec<(char, f64, Vec<(f64, String)>)> {
    let mut out = Vec::new();
    for (first, last) in &page.groups {
        let (a, b) = (styles::edge_point(first, s, lay), styles::edge_point(last, s, lay));
        if a.2 != b.2 {
            continue;
        }
        let side = a.2;
        let ((a0, c), (a1, _)) = (styles::along(a), styles::along(b));
        let (low, high) = (a0.min(a1) - 1.0, a0.max(a1) + 1.0);
        let mut rows: Vec<(f64, String)> = page
            .binds
            .keys()
            .filter_map(|n| {
                let e = styles::edge_point(n, s, lay);
                let at = styles::along(e).0;
                (e.2 == side && low <= at && at <= high).then(|| (at, n.clone()))
            })
            .collect();
        rows.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap().then_with(|| x.1.cmp(&y.1)));
        if !rows.is_empty() {
            out.push((side, c, rows));
        }
    }
    out
}

/// A slider needs + or - at both ends.
fn is_slider(page: &ShipPage, rows: &[(f64, String)]) -> bool {
    let pm = |b: &str| page.binds.get(b).map(|x| x.label == "+" || x.label == "-").unwrap_or(false);
    rows.len() > 1 && pm(&rows[0].1) && pm(&rows[rows.len() - 1].1)
}

/// Button -> "end" or "middle" for every button in a slider (only on the left and right sides).
pub fn slider_parts(page: &ShipPage, c: &Core, s: f64, lay: &Lay) -> Parts {
    let mut out = Parts::new();
    if c.style["groups"].as_str() == Some("slider") {
        for (side, _, rows) in members(page, s, lay) {
            if (side == 'L' || side == 'R') && is_slider(page, &rows) {
                for (_, b) in &rows[1..rows.len() - 1] {
                    out.insert(b.clone(), "middle");
                }
                out.insert(rows[0].1.clone(), "end");
                out.insert(rows[rows.len() - 1].1.clone(), "end");
            }
        }
    }
    out
}

/// Draw the groups in any style except a line at the edge.
fn draw_groups(page: &ShipPage, c: &Core, surf: &mut Surface, style: &str) {
    if style == "none" {
        return;
    }
    let p = &c.paint;
    let (s, lay) = (surf.w as f64, c.osb_layout());
    let inset = util::f(&c.cfg, &["osb", "inset"], 0.0) * s / 768.0;
    let size = util::f(&c.cfg, &["osb", "font_size"], 22.0);
    let dim = p.color("dim");
    let groups = members(page, s, &lay);
    // how much further in a black button's label is, when it had to go past its neighbours
    let lift = |b: &str, label: &str| -> i32 {
        let Some(i) = b.strip_prefix('i').and_then(|i| i.parse().ok()) else { return 0 };
        let size_of = |b: &str, label: &str| p.label_size(label, size, &page.symbol_style(c, b));
        let osb = |n: u32| {
            let b = n.to_string();
            let label = page.binds.get(&b).map(|x| x.label.as_str()).or((n == 18).then_some("MENU"))?;
            Some(size_of(&b, label))
        };
        inner_lift(p, i, size_of(b, label).0, s, &lay, osb).map(|l| rnd(l.0)).unwrap_or(0)
    };
    let mut widest: HashMap<char, f64> = HashMap::new();
    for (side, _, rows) in &groups {
        for (_, b) in rows {
            let label = &page.binds[b].label;
            let w = if side == &'L' || side == &'R' {
                if label == "+" || label == "-" {
                    p.px(24.0)
                } else {
                    p.measure(label, size).0
                }
            } else {
                p.measure(label, size).1 + lift(b, label)
            } as f64;
            let e = widest.entry(*side).or_insert(p.px(24.0) as f64);
            *e = e.max(w);
        }
    }
    let mut cuts: BTreeMap<(char, i64), Vec<i64>> = BTreeMap::new();
    let half = (styles::edge_point("i1", s, &lay).1 - styles::edge_point("1", s, &lay).1).abs() / 2.0;
    for (side, x, rows) in &groups {
        let (side, x) = (*side, *x);
        if side == 'T' || side == 'B' {
            draw_row_group(page, c, surf, style, side, x, rows, inset, size, widest[&side], dim, s, &lay, &mut cuts);
            continue;
        }
        let d = styles::inward(side).0 as f64;
        let (top, bottom) = (rows[0].0, rows[rows.len() - 1].0);
        let column = widest[&side];
        match style {
            "brackets" => {
                let (bx, cap) = (x + d * (inset + column + p.px(14.0) as f64), d * p.px(7.0) as f64);
                let (a, b) = (top - p.px(13.0) as f64, bottom + p.px(13.0) as f64);
                surf.draw_lines(
                    styles::shade(dim, 0.7),
                    false,
                    &[(bx - cap, a), (bx, a), (bx, b), (bx - cap, b)],
                    p.px(1.0),
                );
            }
            "panels" => {
                let mut r =
                    Rect::new(0, 0, rnd(inset + column + p.px(14.0) as f64) + 8, rnd(bottom - top + p.px(48.0) as f64));
                r.set_centery(rnd((top + bottom) / 2.0));
                if d > 0.0 {
                    r.set_left(-8);
                } else {
                    r.set_right(s as i32 + 8);
                }
                p.tile(surf, r, styles::shade(dim, 0.2), 0, 8.0);
            }
            "links" => {
                let cx = x + d * (inset + p.px(11.0) as f64);
                for pair in rows.windows(2) {
                    let (a, b) = (pair[0].0, pair[1].0);
                    if b - a > p.px(42.0) as f64 {
                        surf.draw_line(
                            styles::shade(dim, 0.9),
                            (cx, a + p.px(20.0) as f64),
                            (cx, b - p.px(20.0) as f64),
                            p.px(2.0),
                        );
                    }
                }
            }
            "rocker" => {
                let (near, far) = (p.px(19.0), rnd(inset + column + p.px(11.0) as f64));
                let mut r =
                    Rect::new(0, rnd(top - p.px(22.0) as f64), far - near, rnd(bottom - top + p.px(44.0) as f64));
                if d > 0.0 {
                    r.set_left(rnd(x) + near);
                } else {
                    r.set_right(rnd(x) - near);
                }
                p.tile(surf, r, styles::shade(dim, 0.85), 1, 8.0);
            }
            "dividers" => {
                let ys: Vec<f64> = page
                    .binds
                    .keys()
                    .map(|b| styles::edge_point(b, s, &lay))
                    .filter(|e| e.2 == side)
                    .map(|e| e.1)
                    .collect();
                let here = cuts.entry((side, rnd(x) as i64)).or_default();
                if ys.iter().cloned().fold(f64::MIN, f64::max) > bottom + 1.0 {
                    here.push(rnd(bottom + half) as i64);
                }
                if ys.iter().cloned().fold(f64::MAX, f64::min) < top - 1.0 {
                    here.push(rnd(top - half) as i64);
                }
            }
            "slider" => {
                if is_slider(page, rows) {
                    let (cx, w) = (rnd(x + d * (inset + p.px(12.0) as f64)), p.px(2.0));
                    let (a, b) = (rnd(top + p.px(18.0) as f64), rnd(bottom - p.px(18.0) as f64));
                    surf.fill(styles::shade(dim, 0.9), Rect::new(cx - w / 2, a, w, (b - a).max(0)));
                } else {
                    page.draw_edge_line(c, surf, rows[0].0, rows[rows.len() - 1].0, x, side);
                }
            }
            _ => {}
        }
    }
    for ((side, x), mut ys) in cuts {
        ys.sort();
        ys.dedup();
        if side == 'T' || side == 'B' {
            row_cuts(c, surf, side, x as f64, &ys, inset, widest[&side]);
            continue;
        }
        let d = styles::inward(side).0 as f64;
        let mut last = -99;
        for y in ys {
            if y - last > 4 {
                let (a, b) =
                    (x as f64 + d * p.px(6.0) as f64, x as f64 + d * (inset + widest[&side] + p.px(6.0) as f64));
                p.dotted(surf, (a.min(b), y as f64), (a.max(b), y as f64), "dim");
            }
            last = y;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row_group(
    page: &ShipPage,
    c: &Core,
    surf: &mut Surface,
    style: &str,
    side: char,
    y: f64,
    rows: &[(f64, String)],
    inset: f64,
    size: f64,
    reach: f64,
    dim: Rgb,
    s: f64,
    lay: &Lay,
    cuts: &mut BTreeMap<(char, i64), Vec<i64>>,
) {
    let p = &c.paint;
    let d = styles::inward(side).1 as f64;
    let width = |b: &str| -> f64 {
        let label = page.binds.get(b).map(|x| x.label.as_str()).unwrap_or("MENU");
        (if label == "+" || label == "-" { p.px(24.0) } else { p.measure(label, size).0 }) as f64
    };
    let (first, last) = (rows[0].0, rows[rows.len() - 1].0);
    let (left, right) = (first - width(&rows[0].1) / 2.0, last + width(&rows[rows.len() - 1].1) / 2.0);
    match style {
        "brackets" => {
            let (by, cap) = (y + d * (inset + reach + p.px(14.0) as f64), d * p.px(7.0) as f64);
            let (a, b) = (left - p.px(6.0) as f64, right + p.px(6.0) as f64);
            surf.draw_lines(
                styles::shade(dim, 0.7),
                false,
                &[(a, by - cap), (a, by), (b, by), (b, by - cap)],
                p.px(1.0),
            );
        }
        "panels" => {
            let mut r = Rect::new(
                rnd(left - p.px(12.0) as f64),
                0,
                rnd(right - left + p.px(24.0) as f64),
                rnd(inset + reach + p.px(14.0) as f64) + 8,
            );
            if d > 0.0 {
                r.set_top(-8);
            } else {
                r.set_bottom(s as i32 + 8);
            }
            p.tile(surf, r, styles::shade(dim, 0.2), 0, 8.0);
        }
        "links" => {
            let cy = y + d * (inset + p.measure("H", size).1 as f64 / 2.0);
            for pair in rows.windows(2) {
                let ((xa, a), (xb, b)) = (&pair[0], &pair[1]);
                let (start, stop) = (xa + width(a) / 2.0 + p.px(8.0) as f64, xb - width(b) / 2.0 - p.px(8.0) as f64);
                if stop - start > p.px(10.0) as f64 {
                    surf.draw_line(styles::shade(dim, 0.9), (start, cy), (stop, cy), p.px(2.0));
                }
            }
        }
        "rocker" => {
            let (near, far) = (p.px(19.0), rnd(inset + reach + p.px(11.0) as f64));
            let mut r = Rect::new(rnd(left - p.px(10.0) as f64), 0, rnd(right - left + p.px(20.0) as f64), far - near);
            if d > 0.0 {
                r.set_top(rnd(y) + near);
            } else {
                r.set_bottom(rnd(y) - near);
            }
            p.tile(surf, r, styles::shade(dim, 0.85), 1, 8.0);
        }
        "dividers" => {
            let mut others: Vec<(f64, String)> = page
                .binds
                .keys()
                .map(|b| (styles::edge_point(b, s, lay), b.clone()))
                .filter(|(e, _)| e.2 == side)
                .map(|(e, b)| (e.0, b))
                .collect();
            if side == 'B' {
                others.push((styles::edge_point("18", s, lay).0, "18".into()));
            }
            others.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then_with(|| a.1.cmp(&b.1)));
            let after: Vec<&(f64, String)> = others.iter().filter(|(x, _)| *x > last + 1.0).take(1).collect();
            let before: Vec<&(f64, String)> =
                others.iter().filter(|(x, _)| *x < first - 1.0).collect::<Vec<_>>().into_iter().rev().take(1).collect();
            let mut gaps: Vec<(f64, f64)> = after.iter().map(|(x, b)| (right, x - width(b) / 2.0)).collect();
            gaps.extend(before.iter().map(|(x, b)| (x + width(b) / 2.0, left)));
            let here = cuts.entry((side, rnd(y) as i64)).or_default();
            for (a, b) in gaps {
                if b - a > p.px(6.0) as f64 {
                    here.push(rnd((a + b) / 2.0) as i64);
                }
            }
        }
        _ => page.draw_edge_line(c, surf, first, last, y, side),
    }
}

/// Dividers on the top or bottom row: dotted lines in from the edge, between groups and other buttons.
fn row_cuts(c: &Core, surf: &mut Surface, side: char, y: f64, xs: &[i64], inset: f64, reach: f64) {
    let p = &c.paint;
    let (d, dot) = (styles::inward(side).1 as f64, p.px(3.0));
    let (a, b) = (y + d * p.px(6.0) as f64, y + d * (inset + reach + p.px(6.0) as f64));
    let mut last = -99;
    for &x in xs {
        if x - last > 4 {
            let mut at = rnd(a.min(b));
            while at <= rnd(a.max(b)) - dot {
                surf.fill(p.color("dim"), Rect::new(x as i32 - dot / 2, at, dot, dot));
                at += p.px(9.0);
            }
        }
        last = x;
    }
}

// ---- shared drawing helpers ----

const URGENT: [&str; 2] = ["HIT", "MISL"];

/// Caution light state -> word_row style: dim box = normal, amber = minor, red = major. HIT and MISL blink red
/// whenever they're lit at all.
pub fn caution_style(state: Option<&str>, name: &str) -> &'static str {
    let state = state.unwrap_or("UNSPECIFIED");
    if URGENT.contains(&name) && (state.starts_with("MAJOR") || state.starts_with("MINOR")) {
        return "major_flash";
    }
    if state.starts_with("MAJOR") {
        return if state.ends_with("FLASHING") { "major_flash" } else { "major" };
    }
    if state.starts_with("MINOR") {
        return if state.ends_with("FLASHING") { "minor_flash" } else { "minor" };
    }
    if state == "NOMINAL" {
        "nominal"
    } else {
        "off"
    }
}

/// Text with its capitals centred on pos, rather than the whole line including letter tails.
pub fn caps_text<'a>(
    c: &Core,
    s: &mut Surface,
    text: &str,
    pos: (f64, f64),
    size: f64,
    color: impl Into<Col<'a>>,
    anchor: &str,
) -> Rect {
    let p = &c.paint;
    p.text(s, text, (pos.0, pos.1 - p.cap_shift(p.px(size)) as f64), size, color, anchor, 0)
}

pub const WORD_PAD: f64 = 20.0;
pub const WORD_GAP: f64 = 12.0;

/// Split word_row items into as many rows as it takes to keep each within width (pixels).
pub fn fit_rows(c: &Core, items: &[(String, &'static str)], size: f64, width: f64) -> Vec<Vec<(String, &'static str)>> {
    let p = &c.paint;
    let mut rows: Vec<Vec<(String, &'static str)>> = Vec::new();
    let mut used = 0.0;
    for item in items {
        let w = (p.measure(&item.0, size).0 + p.px(WORD_PAD)) as f64;
        if !rows.is_empty() && used + p.px(WORD_GAP) as f64 + w <= width {
            rows.last_mut().unwrap().push(item.clone());
            used += p.px(WORD_GAP) as f64 + w;
        } else {
            rows.push(vec![item.clone()]);
            used = w;
        }
    }
    rows
}

/// Outside temperature (°C) and its color, blended in between.
const TEMP_COLORS: [(f64, Col<'static>); 7] = [
    (-154.0, Col::C((110, 160, 255))),
    (-60.0, Col::C((90, 220, 255))),
    (0.0, Col::N("info")),
    (40.0, Col::N("info")),
    (90.0, Col::N("warn")),
    (225.0, Col::C((255, 120, 40))),
    (300.0, Col::N("alert")),
];

/// The color for an outside temperature, blended smoothly between TEMP_COLORS.
pub fn temp_color(p: &Painter, temp: f64) -> Rgb {
    if temp <= TEMP_COLORS[0].0 {
        return p.color(TEMP_COLORS[0].1);
    }
    for pair in TEMP_COLORS.windows(2) {
        let ((low, a), (high, b)) = (pair[0], pair[1]);
        if temp <= high {
            let k = (temp - low) / (high - low);
            let (a, b) = (p.color(a), p.color(b));
            let m = |x: u8, y: u8| util::pyround(x as f64 + (y as f64 - x as f64) * k) as u8;
            return (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2));
        }
    }
    p.color(TEMP_COLORS[6].1)
}

fn scaled(c: Rgb, k: f64) -> Rgb {
    ((c.0 as f64 * k) as u8, (c.1 as f64 * k) as u8, (c.2 as f64 * k) as u8)
}

/// Dark tile for a status that applies (green) or something wrong (red).
#[allow(clippy::too_many_arguments)]
pub fn status_tile(c: &Core, s: &mut Surface, text: &str, color: &str, cx: f64, y: f64, w: f64, h: i32, size: f64) {
    let p = &c.paint;
    let mut r = Rect::new(rnd(cx - w / 2.0), 0, rnd(w), h);
    r.set_centery(rnd(y));
    let fill = if color == "alert" { 0.18 } else { 0.28 };
    let col = p.color(color);
    p.tile(s, r, scaled(col, fill), 0, 5.0);
    p.tile(s, r, scaled(col, 0.85), 1, 5.0);
    caps_text(c, s, text, (cx, y), size, color, "center");
}

pub fn tile_height(c: &Core, size: f64) -> i32 {
    c.paint.px(size + 9.0)
}

/// Height of a word_row, including its tiles or double borders.
pub fn row_height(c: &Core, items: &[(String, &'static str)], size: f64) -> f64 {
    let text_h = c.paint.measure("H", size).1;
    items
        .iter()
        .map(
            |(_, style)| {
                if *style == "status" || *style == "fault" {
                    tile_height(c, size)
                } else {
                    text_h + 3 * c.paint.px(4.0)
                }
            },
        )
        .max()
        .unwrap_or(0) as f64
}

/// Draw a row of words with their capitals centred on y. items: (text, style).
pub fn word_row(c: &Core, s: &mut Surface, items: &[(String, &'static str)], y: f64, size: f64, width: f64) {
    let p = &c.paint;
    let sw = s.w as f64;
    let pad = p.px(WORD_PAD);
    let widths: Vec<f64> = items.iter().map(|(t, _)| (p.measure(t, size).0 + pad) as f64).collect();
    let n = items.len();
    let total: f64 = widths.iter().sum();
    let gap = if n > 1 {
        (p.px(28.0) as f64).min((p.px(WORD_GAP) as f64).max((sw * width - total) / (n - 1).max(1) as f64))
    } else {
        0.0
    };
    let mut x = sw / 2.0 - (total + gap * (n as f64 - 1.0).max(0.0)) / 2.0;
    let blink = (c.t * 2.5).rem_euclid(1.0) < 0.6;
    for ((text, style), w) in items.iter().zip(widths) {
        let pos = (x + w / 2.0, y - p.cap_shift(p.px(size)) as f64);
        match *style {
            "minor" | "major" | "minor_flash" | "major_flash" => {
                let col = if style.starts_with("minor") { "warn" } else { "alert" };
                let lit = blink || !style.ends_with("flash");
                p.text(s, text, pos, size, col, "center", DOUBLE | if lit { INVERSE } else { BOX });
            }
            "status" | "fault" => status_tile(
                c,
                s,
                text,
                if *style == "status" { "info" } else { "alert" },
                x + w / 2.0,
                y,
                w,
                tile_height(c, size),
                size,
            ),
            // a light that's there has a line under it, bright while it's on
            "on" | "nominal" => {
                let on = *style == "on";
                p.text(s, text, pos, size, if on { "fg" } else { "dim" }, "center", 0);
                let under = Rect::new(0, 0, rnd(w) - pad / 2, p.px(if on { 3.0 } else { 1.0 }))
                    .anchored("midtop", (rnd(pos.0), rnd(y + p.px(size * 0.52) as f64)));
                s.fill(if on { p.color("accent") } else { p.faint() }, under);
            }
            "alert" => {
                p.text(s, text, pos, size, "alert", "center", 0);
            }
            "soft_alert" => soft_text(c, s, text, pos, size, "alert", SOFT_TEXT),
            "soft_warn" => soft_text(c, s, text, pos, size, "warn", SOFT_WARN),
            "plain" => {
                p.text(s, text, pos, size, "fg", "center", 0);
            }
            _ => {
                p.text(s, text, pos, size, "dim", "center", 0);
            }
        }
        x += w + gap;
    }
}

/// exec hangar brightness, compared with the rest of the page
pub const SOFT_TEXT: f64 = 0.7;
pub const SOFT_LIGHT: f64 = 0.6;
pub const SOFT_WARN: f64 = 0.85;

/// Text that's less bright than a real warning in the same color.
pub fn soft_text(c: &Core, s: &mut Surface, text: &str, pos: (f64, f64), size: f64, color: &str, level: f64) {
    let r = c.paint.text(s, text, pos, size, color, "center", 0);
    c.soften(r, level);
}

pub fn hangar_closing(c: &Core, st: &hangar::HState) -> bool {
    hangar::closing_soon(st, util::f(&c.cfg, &["hangar", "closing_soon_min"], 30.0))
}

/// The site's 5 lights: green is filled, red and empty are hollow.
pub fn draw_hangar_lights(c: &Core, s: &mut Surface, lights: &[&str], y: f64, w: f64, h: f64, gap: f64) {
    let p = &c.paint;
    let x0 = s.w as f64 / 2.0 - (5.0 * w + 4.0 * gap) / 2.0;
    for (i, light) in lights.iter().enumerate() {
        let r = Rect::f(x0 + i as f64 * (w + gap), y, w, h);
        if *light == "green" {
            p.tile(s, r, "accent", 0, 4.0);
        } else {
            p.tile(s, r, if *light == "red" { "alert" } else { "dim" }, 2, 4.0);
        }
        if *light == "green" || *light == "red" {
            c.soften(r.inflate(p.px(8.0), p.px(8.0)), SOFT_LIGHT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_days() {
        assert_eq!(wrap_name("SHORT", 8), "SHORT");
        assert_eq!(wrap_name("CUTLASS BLACK", 8), "CUTLASS\nBLACK");
        assert_eq!(wrap_name("ABCDEFGHIJKL", 8), "ABCDEFGH\nIJKL");
        assert_eq!(day_text("2026-12-02"), "2 DEC 2026");
        assert_eq!(day_text("nope"), "");
        assert_eq!(button_id("04").as_deref(), Some("4"));
        assert_eq!(button_id("18"), None);
        assert_eq!(button_id("i16").as_deref(), Some("i16"));
        assert_eq!(caution_style(Some("MINOR"), "HIT"), "major_flash");
        assert_eq!(caution_style(None, "PWR"), "off");
    }
}
