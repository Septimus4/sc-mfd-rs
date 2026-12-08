//! Short effects that make the MFD feel like part of the ship. Each can be switched off in Settings (cfg["effects"]):
//!
//! - dim: while the game isn't the window in front, the button labels and lights dim, and come back when it is.
//! - link: when you sit down in a seat, DATA LINK and the ship's name appear and the buttons come in, in the style
//!   you've chosen in Settings. When you get up, the buttons flicker as the link drops.
//! - ship_power: the ship's power going off collapses the picture like an old CRT, and coming back on warms it up.
//! - death: dying breaks the picture into static. Then it stays dim until you respawn, which warms it up again.
//!
//! None of them ever delays or eats a press: any button ends them and still does its job.
use crate::canvas::{Blend, Rect, Rgb, Surface};
use crate::core::{Core, PageId, Popup};
use crate::layout;
use crate::render::{apply_glow, rnd, Painter};
use crate::situation::Change;
use crate::util;
use std::collections::BTreeSet;
use std::f64::consts::PI;

pub const NAMES: [&str; 4] = ["dim", "link", "ship_power", "death"];
const DIM_S: f64 = 0.3;
const LINK_UP_S: f64 = 0.8;
const LINK_FLICKER: f64 = 0.08;
const LINK_DARK: f64 = 1.75;
const LINK_TYPE_S: f64 = 0.45;
const LINK_DOWN_S: f64 = 0.45;
pub const DEAD_STATIC_S: f64 = 5.0;
const DEAD_MAX_S: f64 = 300.0;
const NEWS_S: f64 = 15.0;
const STEPS_HZ: f64 = 20.0;
const ROLES: [&str; 3] = ["PILOT", "GUNNER", "CREW"];

pub const LINK_STYLES: [(&str, &str); 5] = [
    ("plate", "Name plate: the ship's name opens large, then moves up into its place"),
    ("scan", "Scan line: the buttons appear behind a line running down the screen"),
    ("handshake", "Handshake: three lines report in, each bringing in a side of the buttons"),
    ("tune", "Tune in: the picture rolls and tears, then locks"),
    ("decode", "Decode: every label unscrambles, one after another around the screen"),
];
pub const LINK_DEFAULT: &str = "plate";

pub fn link_up_s(style: &str) -> f64 {
    match style {
        "plate" => 2.45,
        "scan" => LINK_UP_S,
        "handshake" => 1.5,
        "tune" => 0.95,
        _ => 1.3,
    }
}

pub fn link_banner_s(style: &str) -> f64 {
    match style {
        "plate" => 2.45,
        "scan" => 2.4,
        "handshake" => 3.2,
        "tune" => 2.8,
        _ => 2.8,
    }
}

const LINK_COVERS: [&str; 2] = ["plate", "handshake"];
const MIDDLE: (f64, f64, f64, f64) = (0.13, 0.081, 0.74, 0.749);
const PLATE_Y: f64 = 0.48;
const PLATE_SIZE: i32 = 44;
const PLATE_LAND: (f64, f64) = (1.7, 0.5);
const PLATE_BLOOM: (f64, f64, f64) = (0.45, 0.55, 0.22);
const HANDSHAKE: [(&str, &str, f64, &str); 3] =
    [("CARRIER", "OK", 0.0, "left"), ("SYNC", "OK", 0.45, "right"), ("DATA LINK", "UP", 0.9, "rows")];
const HANDSHAKE_REPORT_S: f64 = 0.4;
const HANDSHAKE_NAME: (f64, f64) = (1.45, 0.4);
const DECODE_ROUND_S: f64 = 0.9;
const DECODE_EACH_S: f64 = 0.4;
const DECODE_NAME: (f64, f64) = (0.25, 0.9);
const GLYPHS: &[u8] = b"ABCDEFGHJKLMNPRSTUVXYZ0123456789#%<>/";
const DIM_LEVEL: f64 = 0.42;
const DARK_LEVEL: f64 = 0.06;

/// A repeatable number from 0 to 1 for a seed, like random.Random(seed).random().
pub fn rand01(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

pub fn hash_str(s: &str) -> u64 {
    s.bytes().fold(1469598103934665603u64, |h, b| (h ^ b as u64).wrapping_mul(1099511628211))
}

/// A small random number source with a seed.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x2545_F491_4F6C_DD1D)
    }
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        rand01(self.0)
    }
    pub fn range(&mut self, a: i32, b: i32) -> i32 {
        if b <= a {
            return a;
        }
        a + (self.next() * (b - a) as f64) as i32
    }
    pub fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

/// text with everything after `part` of the way through it (0-1) swapped for other characters, which change with
/// tick. Spaces and line breaks stay, so it keeps its shape.
pub fn scramble(text: &str, part: f64, seed: u64, tick: u64) -> String {
    if part >= 1.0 {
        return text.to_string();
    }
    let n = text.chars().count().max(1);
    text.chars()
        .enumerate()
        .map(|(j, ch)| {
            let settled = ch == ' ' || ch == '\n' || part > (j + 1) as f64 / n as f64;
            if settled {
                ch
            } else {
                let v = (seed.wrapping_mul(131).wrapping_add(j as u64 * 31).wrapping_add(tick.wrapping_mul(7919)))
                    .wrapping_mul(2654435761)
                    >> 7;
                GLYPHS[(v % GLYPHS.len() as u64) as usize] as char
            }
        })
        .collect()
}

fn side_of(x: f64, y: f64) -> &'static str {
    if !(0.13..=0.87).contains(&y) {
        "rows"
    } else if x < 0.5 {
        "left"
    } else {
        "right"
    }
}

fn clamp(p: f64) -> f64 {
    p.clamp(0.0, 1.0)
}

fn smooth(p: f64) -> f64 {
    let p = clamp(p);
    p * p * (3.0 - 2.0 * p)
}

/// How bright a label is at k (0 = as usual, 1 = dimmed, 2 = dark), as a part of its usual brightness.
pub fn level(k: f64) -> f64 {
    let k = k.clamp(0.0, 2.0);
    if k <= 1.0 {
        1.0 - (1.0 - DIM_LEVEL) * k
    } else {
        DIM_LEVEL + (DARK_LEVEL - DIM_LEVEL) * (k - 1.0)
    }
}

pub struct FxState {
    pub live: bool,
    pub quiet: bool,
    pub dim_k: f64,
    /// ("up" or "down", when it started)
    pub link: Option<(&'static str, f64)>,
    pub link_look: String,
    pub dead: Option<f64>,
    events_since: f64,
    events_done: BTreeSet<(u64, String)>,
    deaths_done: BTreeSet<u64>,
}

impl FxState {
    pub fn new(live: bool) -> Self {
        FxState {
            live,
            quiet: false,
            dim_k: 0.0,
            link: None,
            link_look: LINK_DEFAULT.into(),
            dead: None,
            events_since: util::now(),
            events_done: BTreeSet::new(),
            deaths_done: BTreeSet::new(),
        }
    }
}

fn key(when: f64) -> u64 {
    (when * 1000.0) as u64
}

/// Forget everything: what's playing, and what the game said last.
pub fn reset(c: &mut Core) {
    let deaths: BTreeSet<u64> = c.gl_state().map(|g| g.events.iter().map(|e| key(e.0)).collect()).unwrap_or_default();
    let (live, quiet) = (c.fx.live, c.fx.quiet);
    c.fx = FxState::new(live);
    c.fx.quiet = quiet;
    c.fx.deaths_done = deaths;
}

pub fn on(c: &Core, name: &str) -> bool {
    c.cfg["effects"].get(name).map(util::truthy).unwrap_or(true)
}

/// The style you've chosen for sitting down.
pub fn link_style(c: &Core) -> String {
    let s = c.cfg["effects"]["link_style"].as_str().unwrap_or("");
    if LINK_STYLES.iter().any(|(k, _)| *k == s) {
        s.to_string()
    } else {
        LINK_DEFAULT.into()
    }
}

/// Effects only show on your panel, never on MENU and the other pages, or while the editor's preview is on the MFD.
pub fn showing(c: &Core) -> bool {
    c.fx.live && !c.fx.quiet && !c.mirroring && c.page == PageId::Ship
}

pub fn is_static(c: &Core) -> bool {
    c.fx.dead.map(|d| c.t - d < DEAD_STATIC_S).unwrap_or(false)
}

/// Something is moving, so the picture needs drawing often.
pub fn moving(c: &Core) -> bool {
    showing(c) && (c.fx.link.is_some() || (0.0 < c.fx.dim_k && c.fx.dim_k < 1.0) || is_static(c))
}

/// You're dead, so the ship's HIT and missile alerts aren't yours.
pub fn alerts_hidden(c: &Core) -> bool {
    c.fx.dead.is_some()
}

pub fn update(c: &mut Core, dt: f64, changes: &[Change]) {
    if !c.fx.live {
        return;
    }
    let target = if on(c, "dim") && c.ship_paused && c.page == PageId::Ship { 1.0 } else { 0.0 };
    let step = dt.min(0.1) / DIM_S;
    c.fx.dim_k = if target > c.fx.dim_k { target.min(c.fx.dim_k + step) } else { target.max(c.fx.dim_k - step) };
    for ch in changes {
        follow(c, ch);
    }
    follow_events(c);
    if let Some((kind, at)) = c.fx.link {
        let lasts = if kind == "up" { link_up_s(&c.fx.link_look) } else { LINK_DOWN_S };
        if c.t - at > lasts {
            c.fx.link = None;
        }
    }
    if let Some(d) = c.fx.dead {
        if c.t - d > DEAD_MAX_S {
            log::info!("effect: the game never said you'd respawned, so the picture is back");
            c.fx.dead = None;
        }
    }
}

fn follow(c: &mut Core, ch: &Change) {
    let ejecting = c.eject_watch.is_some() || c.t < c.signal_lost_until;
    match ch {
        Change::Sit(ship, role) => {
            if c.fx.dead.is_some() {
                log::info!(
                    "effect: you're seated in {}, so you're not dead any more",
                    ship.as_deref().unwrap_or("a ship")
                );
                c.fx.dead = None;
            }
            if !ejecting {
                link_up(c, ship.clone().unwrap_or_default(), role.clone());
            }
        }
        Change::Stand(ship) => {
            if !ejecting && c.fx.dead.is_none() {
                link_down(c, ship.as_deref().unwrap_or(""));
            }
        }
        Change::Power(on_, ship) => ship_power(c, *on_, ship.as_deref().unwrap_or("the ship")),
    }
}

fn follow_events(c: &mut Core) {
    let events: Vec<(f64, String)> = c.game_tlm.as_ref().map(|g| g.events()).unwrap_or_default();
    let keys: BTreeSet<(u64, String)> = events.iter().map(|(w, n)| (key(*w), n.clone())).collect();
    c.fx.events_done = c.fx.events_done.intersection(&keys).cloned().collect();
    for (when, name) in &events {
        let k = (key(*when), name.clone());
        if *when >= c.fx.events_since && !c.fx.events_done.contains(&k) {
            c.fx.events_done.insert(k);
            event(c, name, "telemetry");
        }
    }
    let Some(gl) = c.gl_state() else { return };
    for (when, text, _) in gl.events.iter() {
        if text.starts_with("YOU DIED") && !c.fx.deaths_done.contains(&key(*when)) {
            c.fx.deaths_done.insert(key(*when));
            if util::now() - when < NEWS_S {
                event(c, "ACTOR_DEAD", "Game.log");
            }
        }
    }
}

/// Something the game says happened to you.
pub fn event(c: &mut Core, name: &str, source: &str) {
    if !c.fx.live {
        return;
    }
    log::info!("game event: {name} (from {source})");
    if name == "ACTOR_DEAD" {
        die(c, source);
    } else if name == "ACTOR_RESPAWN" || name == "ACTOR_SPAWN" {
        respawn(c, name);
    }
}

fn link_up(c: &mut Core, ship: String, role: Option<String>) {
    if !on(c, "link") || !showing(c) {
        return;
    }
    let role = role.filter(|r| ROLES.contains(&r.as_str()));
    c.fx.link = Some(("up", c.t));
    c.fx.link_look = link_style(c);
    let title = match &role {
        Some(r) => format!("DATA LINK · {r}"),
        None => "DATA LINK".into(),
    };
    c.popup = Some((Popup::Link(title, ship.clone(), c.t), c.t + link_banner_s(&c.fx.link_look)));
    log::info!(
        "effect: data link with {ship}{} ({})",
        role.map(|r| format!(" ({r})")).unwrap_or_default(),
        c.fx.link_look
    );
}

/// Play sitting down now, for the Settings tab: with the ship you're in, or a made-up name.
pub fn demo(c: &mut Core) {
    let tel = c.tel();
    let seated = tel.live && tel.ship.is_some();
    let (ship, role) = if seated {
        (tel.ship.clone().unwrap(), tel.crew_role.clone())
    } else {
        ("YOUR SHIP'S NAME".into(), Some("PILOT".into()))
    };
    link_up(c, ship, role);
}

fn link_down(c: &mut Core, ship: &str) {
    if !on(c, "link") || !showing(c) {
        return;
    }
    c.fx.link = Some(("down", c.t));
    if matches!(c.popup, Some((Popup::Link(..), _))) {
        c.popup = None;
    }
    log::info!("effect: the data link with {ship} dropped");
}

fn ship_power(c: &mut Core, on_: bool, ship: &str) {
    if !on(c, "ship_power") || !showing(c) {
        return;
    }
    c.fx.link = None;
    if on_ {
        c.crt_off.stop();
        c.crt.start(0.0);
        log::info!("effect: {ship}'s power came on, so the picture warms up");
    } else {
        c.crt.stop();
        c.crt_off.start(0.0);
        log::info!("effect: {ship}'s power went off, so the picture collapses");
    }
}

fn die(c: &mut Core, source: &str) {
    if c.fx.dead.is_some() || !on(c, "death") {
        return;
    }
    c.fx.dead = Some(c.t);
    c.fx.link = None;
    c.crt.stop();
    c.crt_off.stop();
    if matches!(c.popup, Some((Popup::Link(..), _))) {
        c.popup = None;
    }
    log::info!("effect: you died ({source}): static, then dim until you respawn");
}

fn respawn(c: &mut Core, name: &str) {
    if c.fx.dead.is_none() {
        return;
    }
    c.fx.dead = None;
    log::info!("effect: you respawned ({name}), so the picture warms up");
    if showing(c) {
        c.crt_off.stop();
        c.crt.start(0.0);
    }
}

/// A button was pressed: whatever's playing ends, and the press still does its job.
pub fn skip(c: &mut Core) {
    c.fx.link = None;
    if LINK_COVERS.contains(&c.fx.link_look.as_str()) && matches!(c.popup, Some((Popup::Link(..), _))) {
        c.popup = None;
    }
    if c.fx.dead.is_some() {
        log::info!("effect: a button brought the picture back");
        c.fx.dead = None;
    }
}

// ---- how things look ----

/// How dim one label is: 0 = as usual, 1 = its dim color, 2 = black. n: the button. y, x: how far down and across the
/// screen it is (0-1).
pub fn label_k(c: &Core, n: &str, y: f64, x: f64) -> f64 {
    if !showing(c) {
        return 0.0;
    }
    let k = c.fx.dim_k.max(if c.fx.dead.is_some() { 1.0 } else { 0.0 });
    let Some((kind, at)) = c.fx.link else { return k };
    let since = c.t - at;
    if kind == "up" {
        return k.max(coming_in(c, &c.fx.link_look, since, x, y));
    }
    // down: each label flickers on its own, less and less often
    let mut rng = Rng::new(hash_str(&format!("{} {n}", (c.t * 24.0) as i64)));
    if rng.next() < 0.7 * (1.0 - since / LINK_DOWN_S) {
        return k.max([1.0, 1.6, 2.0][(rng.next() * 3.0) as usize % 3]);
    }
    k
}

fn coming_in(c: &Core, style: &str, since: f64, x: f64, y: f64) -> f64 {
    let flicker = if (c.t * 30.0) as i64 % 2 != 0 { 0.0 } else { 1.2 };
    match style {
        "scan" => {
            let line = line_y(since);
            if line < y {
                LINK_DARK
            } else if line - y < LINK_FLICKER {
                flicker
            } else {
                0.0
            }
        }
        "plate" => {
            let (first, spread, fade) = PLATE_BLOOM;
            let far = (x - 0.5).hypot(y - PLATE_Y) / 0.7;
            LINK_DARK * (1.0 - clamp((since - first - far * spread) / fade))
        }
        "handshake" => {
            let side = side_of(x, y);
            let lit = HANDSHAKE.iter().find(|h| h.3 == side).map(|h| h.2 + HANDSHAKE_REPORT_S).unwrap_or(0.0);
            if since < lit {
                LINK_DARK
            } else if since - lit < 0.18 {
                flicker
            } else {
                0.0
            }
        }
        "decode" => {
            let part = decode_part(x, y, since);
            if part < 0.0 {
                LINK_DARK
            } else if part < 1.0 {
                0.5
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn decode_part(x: f64, y: f64, since: f64) -> f64 {
    let around = ((y - 0.5).atan2(x - 0.5) + 0.75 * PI).rem_euclid(2.0 * PI) / (2.0 * PI);
    (since - DECODE_ROUND_S * around) / DECODE_EACH_S
}

/// A label's words right now: scrambled while the decode style is still working on them.
pub fn label_text(c: &Core, n: &str, x: f64, y: f64, text: &str) -> String {
    match c.fx.link {
        Some(("up", at)) if showing(c) && c.fx.link_look == "decode" => {
            let part = decode_part(x, y, c.t - at);
            if part >= 1.0 {
                text.to_string()
            } else {
                scramble(text, part, n.bytes().map(|b| b as u64).sum(), (c.t * 22.0) as u64)
            }
        }
        _ => text.to_string(),
    }
}

fn line_y(since: f64) -> f64 {
    -0.05 + 1.1 * smooth(since / LINK_UP_S)
}

/// The button lights' level, from your usual one and the lowest step.
pub fn light_level(c: &Core, usual: u8, low: u8) -> u8 {
    if !showing(c) {
        return usual;
    }
    let k = c.fx.dim_k.max(if c.fx.dead.is_some() { 1.0 } else { 0.0 });
    let k = (k * 4.0).floor() / 4.0;
    let (usual, low) = (usual as f64, low as f64);
    let mut lv = (usual + (low - usual) * k).round();
    if let Some((kind, at)) = c.fx.link {
        let since = ((c.t - at) * STEPS_HZ).floor() / STEPS_HZ;
        if kind == "up" {
            lv = (low + (lv - low) * smooth(since / LINK_UP_S)).round();
        } else if rand01((c.t * 12.0) as u64) < 0.5 {
            lv = low;
        }
    }
    lv.clamp(0.0, 255.0) as u8
}

fn shade(c: Rgb, k: f64) -> Rgb {
    let f = |v: u8| (v as f64 * k).round().clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

/// What sitting down does to the page itself, drawn on it before its glow.
pub fn draw_over(c: &Core, sym: &mut Surface, s: i32) {
    let Some(("up", at)) = c.fx.link else { return };
    if !showing(c) {
        return;
    }
    let (p, since) = (&c.paint, c.t - at);
    let fg = p.color("fg");
    match c.fx.link_look.as_str() {
        "scan" => {
            let y = (line_y(since) * s as f64).round() as i32;
            sym.fill_blend(shade(fg, 0.10), Some(Rect::new(0, y - p.px(18.0), s, p.px(18.0))), Blend::Add);
            sym.fill_blend(shade(fg, 0.55), Some(Rect::new(0, y - p.px(2.0), s, p.px(2.0))), Blend::Add);
        }
        "plate" => {
            let back = smooth((since - 2.0) / 0.4);
            if back < 1.0 {
                let f = s as f64;
                c.soften(Rect::new(rnd(f * MIDDLE.0), rnd(f * MIDDLE.1), rnd(f * MIDDLE.2), rnd(f * MIDDLE.3)), back);
            }
        }
        "tune" => tune(c, sym, s, since),
        _ => {}
    }
}

fn tune(c: &Core, sym: &mut Surface, s: i32, since: f64) {
    let (p, t) = (&c.paint, c.t);
    let left = 1.0 - clamp(since / link_up_s("tune"));
    let picture = sym.clone();
    sym.fill_all((0, 0, 0));
    let band = 2.max(p.px(10.0));
    let roll = ((left * left * s as f64 * 1.6).round() as i32).rem_euclid(s);
    let tear = p.px(60.0) as f64 * left * left;
    let mut y = 0;
    while y < s {
        let wild = rand01(hash_str(&format!("{} {}", (t * 12.0) as i64, y / (band * 6)))) < 0.6;
        let dx = ((rand01(hash_str(&format!("{} {y}", (t * 40.0) as i64))) - 0.5)
            * 2.0
            * tear
            * if wild { 1.0 } else { 0.2 })
        .round() as i32;
        sym.blit_area(&picture, dx, y, Rect::new(0, (y + s - roll).rem_euclid(s), s, band), Blend::Copy);
        y += band;
    }
    let mut rng = Rng::new((t * 30.0) as u64);
    let hiss = shade(p.color("dim"), 0.5 * left);
    for _ in 0..(220.0 * left).round() as i32 {
        let r = Rect::new(rng.range(0, s), rng.range(0, s), rng.range(p.px(6.0), p.px(48.0)), p.px(3.0));
        sym.fill(hiss, r);
    }
    let sweep = shade(p.color("fg"), 0.10 * left);
    sym.fill_blend(
        sweep,
        Some(Rect::new(0, ((since * 0.8 * s as f64).round() as i32).rem_euclid(s), s, p.px(50.0))),
        Blend::Add,
    );
}

// ---- DATA LINK and the ship's name ----

/// DATA LINK (and your seat) and the ship's name, in the style it's playing in. Drawn after the page's glow and
/// dimming, like a popup.
pub fn draw_banner(c: &Core, sym: &mut Surface, s: i32, title: &str, ship: &str, at: f64, popup_rect: Rect) {
    let style = c.fx.link_look.as_str();
    let since = c.t - at;
    match style {
        "plate" => plate(c, sym, s, title, ship, since),
        "handshake" => handshake(c, sym, s, title, ship, since),
        _ => {
            if style != "tune" || since >= link_up_s("tune") {
                let shift = if style == "tune" { link_up_s("tune") + 0.05 } else { 0.0 };
                boxed(c, sym, title, ship, since - shift, style, popup_rect);
            }
        }
    }
}

fn boxed(c: &Core, sym: &mut Surface, title: &str, ship: &str, since: f64, style: &str, area: Rect) {
    let p = &c.paint;
    let mut panel = Surface::new(area.w, area.h);
    let border = panel.rect().inflate(-2 * p.px(5.0), -2 * p.px(5.0));
    p.tile(&mut panel, border, "fg", 3, 5.0);
    let inside = border.inflate(-2 * p.px(18.0), -2 * p.px(11.0));
    let (small, mut size) = (18.0, 32.0);
    while size > 16.0 && p.measure(ship, size).0 > inside.w {
        size -= 1.0;
    }
    p.text(
        &mut panel,
        title,
        (inside.centerx() as f64, (inside.y + p.px(7.0) - p.cap_shift(p.px(small))) as f64),
        small,
        "dim",
        "center",
        0,
    );
    let left = inside.centerx() as f64 - p.measure(ship, size).0 as f64 / 2.0;
    let y = (inside.bottom() - p.px(15.0) - p.cap_shift(p.px(size))) as f64;
    if style == "decode" {
        let (start, lasts) = DECODE_NAME;
        p.text(
            &mut panel,
            &scramble(ship, (since - start) / lasts, 99, (c.t * 22.0) as u64),
            (left, y),
            size,
            "fg",
            "midleft",
            0,
        );
    } else {
        typed(p, &mut panel, ship, clamp(since / LINK_TYPE_S), left, y, (inside.bottom() - p.px(15.0)) as f64, size);
    }
    apply_glow(&mut panel, c.glow);
    sym.blit(&panel, area.x, area.y, Blend::Copy);
}

/// Text typing itself out from `left`, with a block where the next letter goes.
fn typed(p: &Painter, panel: &mut Surface, text: &str, part: f64, left: f64, y: f64, middle: f64, size: f64) {
    let n = (text.chars().count() as f64 * part).ceil() as usize;
    let shown: String = text.chars().take(n).collect();
    if !shown.is_empty() {
        p.text(panel, &shown, (left, y), size, "fg", "midleft", 0);
    }
    if part < 1.0 {
        let (w, h) = (p.px(size * 0.5), p.px(size * 0.62));
        let x = left + if shown.is_empty() { 0.0 } else { p.measure(&shown, size).0 as f64 } + p.px(3.0) as f64;
        panel.fill(p.color("fg"), Rect::new(x.round() as i32, (middle - h as f64 / 2.0).round() as i32, w, h));
    }
}

/// Where your panel's Ship name widget draws the name: (how far down its middle is in pixels, its size).
fn ship_spot(c: &Core, s: i32) -> Option<(f64, f64)> {
    let w = &c.ship_widgets;
    for area in layout::AREA_NAMES {
        let items = layout::area_items(w, area);
        let Ok(spots) = layout::arrange(area, &items) else { continue };
        for (item, (top, bottom)) in items.iter().zip(spots) {
            if item["type"].as_str() == Some("ship") {
                let first = area == "middle" && top == layout::area("middle").start;
                let top = if first { s as f64 * 0.26 + c.paint.px(12.0) as f64 } else { s as f64 * top };
                let k =
                    layout::SIZES.iter().find(|(n, _)| Some(*n) == item["size"].as_str()).map(|x| x.1).unwrap_or(1.0);
                return Some(((top + s as f64 * bottom) / 2.0, 28.0 * k));
            }
        }
    }
    None
}

fn plate(c: &Core, sym: &mut Surface, s: i32, title: &str, ship: &str, since: f64) {
    let p = &c.paint;
    let land = smooth((since - PLATE_LAND.0) / PLATE_LAND.1);
    let spot = ship_spot(c, s);
    let name: String = ship.chars().take(24).collect();
    let mut big = PLATE_SIZE;
    while big > 20 && p.measure(&name, big as f64).0 as f64 > s as f64 * 0.6 {
        big -= 1;
    }
    let size = match spot {
        Some((_, sz)) => (big as f64 + (sz.min(big as f64) - big as f64) * land).round(),
        None => big as f64,
    };
    let sf = s as f64;
    let y = sf * PLATE_Y + spot.map(|(y0, _)| (y0 - sf * PLATE_Y) * land).unwrap_or(0.0);
    let fade = 1.0 - land;
    let gone = if spot.is_some() { smooth((since - 2.15) / 0.3) } else { land };
    let (w, h) = p.measure(&name, size);
    let height = p.px(150.0);
    let cy = height / 2 - p.px(18.0);
    let mut layer = Surface::new(s, height);
    let fg = p.color("fg");
    let dimc = p.color("dim");
    let shown = smooth((since - 0.08) / 0.45);
    layer.set_clip(Some(Rect::new(
        (sf / 2.0 - shown * (w as f64 / 2.0 + 4.0)).round() as i32,
        0,
        (shown * (w as f64 + 8.0)).round() as i32,
        height,
    )));
    p.text(&mut layer, &name, (sf / 2.0, cy as f64), size, shade(fg, clamp(1.0 - gone)), "center", 0);
    layer.set_clip(None);
    if fade > 0.0 {
        let gap = (w as f64 / 2.0 + p.px(22.0) as f64) * smooth(since / 0.3);
        for (mark, side) in [("[", -1.0), ("]", 1.0)] {
            p.text(
                &mut layer,
                mark,
                (sf / 2.0 + side * gap, cy as f64),
                size + 8.0,
                shade(fg, clamp(fade)),
                "center",
                0,
            );
        }
        let bar = (w as f64 * smooth((since - 0.3) / 0.4)).round() as i32;
        let under = cy + (h as f64 * 0.85).round() as i32;
        if bar > 0 {
            layer.fill(
                shade(fg, clamp(0.9 * fade)),
                Rect::new((sf / 2.0 - bar as f64 / 2.0).round() as i32, under, bar, p.px(3.0)),
            );
        }
        p.text(
            &mut layer,
            title,
            (sf / 2.0, (under + p.px(26.0)) as f64),
            18.0,
            shade(dimc, clamp(clamp((since - 0.6) / 0.2) * fade)),
            "center",
            0,
        );
    }
    apply_glow(&mut layer, c.glow);
    sym.blit(&layer, 0, y.round() as i32 - cy, Blend::Add);
}

fn handshake(c: &Core, sym: &mut Surface, s: i32, title: &str, ship: &str, since: f64) {
    let p = &c.paint;
    let mut area = Rect::new(0, 0, (s as f64 * 0.68).round() as i32, p.px(240.0));
    area.set_center((s / 2, (s as f64 * 0.485).round() as i32));
    let mut panel = Surface::new(area.w, area.h);
    let border = panel.rect().inflate(-2 * p.px(5.0), -2 * p.px(5.0));
    p.tile(&mut panel, border, "fg", 3, 5.0);
    let inside = border.inflate(-2 * p.px(24.0), -2 * p.px(20.0));
    let (size, row) = (22.0, p.px(38.0));
    let dots_at = inside.x + HANDSHAKE.iter().map(|h| p.measure(h.0, size).0).max().unwrap_or(0) + p.px(14.0);
    for (n, (text, report, at, _)) in HANDSHAKE.iter().enumerate() {
        let going = since - at;
        if going < 0.0 {
            continue;
        }
        let y = (inside.y + p.px(12.0) + n as i32 * row - p.cap_shift(p.px(size))) as f64;
        let k = (text.len() as f64 * clamp(going / 0.12)).ceil() as usize;
        p.text(&mut panel, &text[..k.min(text.len())], (inside.x as f64, y), size, "fg", "midleft", 0);
        let room = inside.right() - p.measure(report, size).0 - p.px(14.0) - dots_at;
        let dot_w = p.measure(".", size).0.max(1);
        let ndots = (room as f64 / dot_w as f64 * clamp((going - 0.12) / (HANDSHAKE_REPORT_S - 0.14))) as usize;
        if ndots > 0 {
            p.text(&mut panel, &".".repeat(ndots), (dots_at as f64, y), size, "dim", "midleft", 0);
        }
        if going >= HANDSHAKE_REPORT_S {
            p.text(&mut panel, report, (inside.right() as f64, y), size, "fg", "midright", 0);
        }
    }
    let (start, lasts) = HANDSHAKE_NAME;
    if since >= start {
        let mut big = 30.0;
        while big > 16.0 && p.measure(ship, big).0 > inside.w {
            big -= 1.0;
        }
        let middle = (inside.bottom() - p.px(40.0)) as f64;
        let left = inside.centerx() as f64 - p.measure(ship, big).0 as f64 / 2.0;
        typed(
            p,
            &mut panel,
            ship,
            clamp((since - start) / lasts),
            left,
            middle - p.cap_shift(p.px(big)) as f64,
            middle,
            big,
        );
        p.text(
            &mut panel,
            title,
            (inside.centerx() as f64, (inside.bottom() - p.px(6.0) - p.cap_shift(p.px(16.0))) as f64),
            16.0,
            "dim",
            "center",
            0,
        );
    }
    apply_glow(&mut panel, c.glow);
    let closing = 1.0 - clamp((since - (link_banner_s("handshake") - 0.2)) / 0.2);
    if closing < 1.0 {
        let m = (255.0 * closing).round() as u8;
        panel.fill_blend((m, m, m), None, Blend::Mult);
    }
    sym.blit(&panel, area.x, area.y, Blend::Copy);
}
