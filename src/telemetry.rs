//! Ship data for the pages: live from the game's telemetry stream when it is running, otherwise simulated so the
//! pages still show something sensible. `source` says which ("TLM" live, "SIM" simulated).
use crate::gamelog::pretty_ship;
use crate::proto::Msg;
use crate::sctelemetry::{Contract, GameTelemetry, STALE_S};
use crate::ships::{title as ship_title, ShipList};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub const NAV_HOLD_S: f64 = 1.0;
pub const JUMP_HOLD_S: f64 = 1.0;

pub const POWER: [(&str, &str); 9] = [
    ("powerplants", "PWR"),
    ("engines", "THR"),
    ("weapons", "WPN"),
    ("shield_generators", "SHLD"),
    ("coolers", "COOL"),
    ("sensors", "RADR"),
    ("life_support", "LIFE"),
    ("gravity_generators", "GRAV"),
    ("shield_emitters", "EMIT"),
];
pub const ANNUN: [(&str, &str); 10] = [
    ("pwr", "PWR"),
    ("wpn", "WPN"),
    ("thr", "THR"),
    ("shld", "SHLD"),
    ("cool", "COOL"),
    ("qdrv", "QTM"),
    ("radr", "RADR"),
    ("prox", "PROX"),
    ("hit", "HIT"),
    ("misl", "MISL"),
];
pub const IFCS: [(&str, &str); 5] = [
    ("ifcs_coupled", "CPLD"),
    ("ifcs_esp", "ESP"),
    ("ifcs_g_safe", "GSAFE"),
    ("ifcs_speed_limiter", "LIMIT"),
    ("ifcs_proximity_assist", "PROX"),
];
pub const MOVING_PARTS: [&str; 3] = ["gear", "vtol", "transform"];

/// (the game has taken over the flight assists, it's for a quantum jump), from what it reports.
pub fn flying_itself(
    limiter_enabled: bool,
    limiter_active: bool,
    esp_active: bool,
    quantum_light: Option<&str>,
) -> (bool, bool) {
    let taken = limiter_active && !limiter_enabled && !esp_active;
    (taken, taken && quantum_light != Some("OFF"))
}

/// (the name to show, the game's own words if different, its ejection seats).
pub fn name_ship(ships: Option<&ShipList>, name: &str, class_name: &str) -> (String, Option<String>, Option<i64>) {
    let raw = if name.is_empty() { class_name } else { name };
    let plain = if raw.contains('_') { pretty_ship(raw) } else { raw.to_uppercase() };
    let found = ships.and_then(|s| s.find(&[Some(name), Some(class_name)]));
    match found {
        None => (plain, None, None),
        Some(f) => {
            let shown = ship_title(&f);
            let alias = if plain != shown { Some(plain) } else { None };
            (shown, alias, f["eject"].as_i64())
        }
    }
}

pub type Labels = BTreeMap<String, bool>;

/// One of the ship's weapons, as the telemetry reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weapon {
    pub name: String,
    pub powered: bool,
    pub ready: bool,
    pub in_preset: bool,
}

/// The quantum drive, as the game's HUD shows it. Where it's going is the waypoint (ShipData::wp_name, wp_range).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Jump {
    /// OFF, IDLE, ALIGNING, TRAVELING or COOLDOWN
    pub state: String,
    pub spool: f64,
    pub calibration: f64,
    /// seconds left, only while traveling
    pub eta: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct ShipData {
    pub source: &'static str,
    pub live: bool,
    pub ship: Option<String>,
    pub ship_alias: Option<String>,
    pub eject_seats: Option<i64>,
    pub transform: Option<String>,
    pub heading: Option<f64>,
    pub speed: Option<f64>,
    pub altitude: Option<f64>,
    pub radar_alt: Option<f64>,
    pub vsi: Option<f64>,
    pub g: Option<(f64, f64)>,
    pub boost: Option<(bool, Option<f64>)>,
    pub h2: Option<f64>,
    pub qt: Option<f64>,
    pub landed: Option<bool>,
    pub gear: Option<String>,
    pub vtol: Option<String>,
    pub lights: Option<bool>,
    pub light_amp: Option<bool>,
    pub doors_locked: Option<bool>,
    pub doors_open: Option<bool>,
    pub staggered_fire: Option<bool>,
    /// your seat's weapons (empty when the game doesn't say), the fire preset, and whether gimbals are locked
    pub weapons: Vec<Weapon>,
    pub weapon_preset: Option<String>,
    pub gimbals_locked: Option<bool>,
    /// countermeasures left: decoys and noise
    pub decoys: Option<u32>,
    pub noise: Option<u32>,
    pub quantum: bool,
    pub taken_over: bool,
    pub nav: bool,
    pub power: Labels,
    pub annun: BTreeMap<String, String>,
    pub ifcs: Labels,
    pub on_foot: Option<bool>,
    pub locomotion: Option<String>,
    pub crew_role: Option<String>,
    pub health: Option<f64>,
    pub oxygen: Option<f64>,
    pub breathable: Option<bool>,
    pub ext_temp: Option<f64>,
    pub wp_name: Option<String>,
    pub wp_bearing: Option<f64>,
    pub wp_range: Option<f64>,
    // ---- since 5.0; None (or empty) when the game doesn't say ----
    /// MAIN MENU, LOADING or IN GAME
    pub game_state: Option<&'static str>,
    pub maker: Option<String>,
    /// hull and shields, 0 to 1. The faces are front, back, left, right: 1 (a bubble), 2 or 4 of them
    pub hull: Option<f64>,
    pub shield: Option<f64>,
    pub shield_faces: Vec<f64>,
    /// NAV, SCM or STEALTH, and whether it has finished spooling
    pub master_mode: Option<(&'static str, bool)>,
    pub jump: Option<Jump>,
    /// what your seat is set to: MINING, SALVAGE, SCANNING...
    pub operator_mode: Option<String>,
    /// from the star system down to where you are
    pub place: Vec<String>,
    pub jurisdiction: Option<String>,
    pub armistice: Option<bool>,
    pub crime: Option<u32>,
    pub contract: Option<Contract>,
    /// 0 to 1, 1 is full
    pub food: Option<f64>,
    pub water: Option<f64>,
    pub body_temp: Option<f64>,
    pub heart_rate: Option<f64>,
    pub radiation: Option<f64>,
    pub air_density: Option<f64>,
}

impl ShipData {
    pub fn new() -> Self {
        ShipData { source: "SIM", ..Default::default() }
    }

    pub fn part(&self, key: &str) -> Option<&String> {
        match key {
            "gear" => self.gear.as_ref(),
            "vtol" => self.vtol.as_ref(),
            "transform" => self.transform.as_ref(),
            _ => None,
        }
    }

    pub fn set_part(&mut self, key: &str, v: Option<String>) {
        match key {
            "gear" => self.gear = v,
            "vtol" => self.vtol = v,
            "transform" => self.transform = v,
            _ => {}
        }
    }

    pub fn switch(&self, key: &str) -> Option<bool> {
        match key {
            "lights" => self.lights,
            "light_amp" => self.light_amp,
            "doors_locked" => self.doors_locked,
            "doors_open" => self.doors_open,
            "landed" => self.landed,
            "staggered_fire" => self.staggered_fire,
            "gimbals_locked" => self.gimbals_locked,
            "nav_mode" => self.master_mode.map(|m| m.0 == "NAV"),
            _ => None,
        }
    }

    pub fn set_switch(&mut self, key: &str, v: Option<bool>) {
        match key {
            "lights" => self.lights = v,
            "light_amp" => self.light_amp = v,
            "doors_locked" => self.doors_locked = v,
            "doors_open" => self.doors_open = v,
            "landed" => self.landed = v,
            "staggered_fire" => self.staggered_fire = v,
            "gimbals_locked" => self.gimbals_locked = v,
            "nav_mode" => {
                self.master_mode = v.map(|nav| (if nav { "NAV" } else { "SCM" }, true));
                self.nav = v == Some(true);
            }
            _ => {}
        }
    }

    /// True while landing gear, VTOL or the ship's transform is moving (never in quantum travel), or the master mode is
    /// still spooling.
    pub fn transit_of(&self, key: &str) -> bool {
        if key == "nav_mode" {
            return self.master_mode.is_some_and(|m| !m.1);
        }
        if self.quantum {
            return false;
        }
        MOVING_PARTS.contains(&key)
            && matches!(self.part(key).map(|s| s.as_str()), Some("DEPLOYING") | Some("RETRACTING"))
    }

    /// "lit" while a door is open, or "words" while the doors are unlocked.
    pub fn caution_of(&self, key: &str) -> Option<&'static str> {
        if key == "doors_open" && self.doors_open == Some(true) {
            return Some("lit");
        }
        if key == "doors_locked" && self.doors_locked == Some(false) {
            return Some("words");
        }
        None
    }

    pub fn gunner(&self) -> bool {
        self.crew_role.as_deref() == Some("GUNNER")
    }

    fn pw(&self, k: &str) -> bool {
        self.power.get(k).copied().unwrap_or(false)
    }

    /// On/off state for SHIP page buttons, None if unknown.
    pub fn state_of(&self, key: &str) -> Option<bool> {
        let has = !self.power.is_empty();
        match key {
            "power_all" => {
                if has {
                    Some(self.power.iter().filter(|(k, _)| *k != "GRAV").all(|(_, v)| *v))
                } else {
                    None
                }
            }
            "flight_ready" => {
                if has {
                    Some(self.pw("PWR") && self.pw("THR"))
                } else {
                    None
                }
            }
            "shields" => {
                if has {
                    Some(self.pw("SHLD") && self.power.get("EMIT").copied().unwrap_or(true))
                } else {
                    None
                }
            }
            "weapons" => {
                if has {
                    self.power.get("WPN").copied()
                } else {
                    None
                }
            }
            "engines" => {
                if has {
                    self.power.get("THR").copied()
                } else {
                    None
                }
            }
            "gear" | "vtol" | "transform" => self.part(key).map(|v| v == "DEPLOYED" || v == "DEPLOYING"),
            _ => self.switch(key),
        }
    }
}

/// Something that gives ship data each frame: the simulation, the live game, or the preview's made-up ship.
pub trait Telemetry: Send {
    fn update(&mut self, dt: f64);
    fn data(&self) -> &ShipData;
    /// The made-up ship of the editor's preview: what pressing a button with this status light would do.
    fn toggle(&mut self, _state: &str) {}
    /// Name the ship you're in again (the ship list was switched on or off).
    fn forget_names(&mut self) {}
    fn as_any(&mut self) -> &mut dyn std::any::Any;
}

pub struct SimTelemetry {
    pub d: ShipData,
    t: f64,
}

impl SimTelemetry {
    pub fn new() -> Self {
        let mut s = SimTelemetry { d: ShipData::new(), t: 0.0 };
        s.d.heading = Some(274.0);
        s.step(0.0);
        s
    }

    fn step(&mut self, dt: f64) {
        self.t += dt;
        let t = self.t;
        let d = &mut self.d;
        d.ship = Some("SIMULATED SHIP".into());
        d.heading = Some((d.heading.unwrap_or(274.0) + 4.0 * dt).rem_euclid(360.0));
        d.speed = Some(212.0 + 35.0 * (t / 9.0).sin());
        d.altitude = Some(12000.0 + 800.0 * (t / 30.0).sin());
        d.radar_alt = None;
        d.vsi = Some(26.0 * (t / 30.0).cos());
        d.g = Some((1.0 + 0.6 * (t / 4.0).sin().abs(), 9.0));
        d.boost = Some(((t / 6.0).sin() > 0.8, Some(0.5 + 0.5 * (t / 20.0).sin())));
        d.h2 = Some(0.25 + 0.70 * (1.0 - (t / 900.0).rem_euclid(1.0)));
        d.qt = Some(0.64);
        d.landed = Some(false);
        d.gear = Some("RETRACTED".into());
        d.vtol = Some("RETRACTED".into());
        d.lights = Some(false);
        d.light_amp = Some(false);
        d.doors_locked = Some(true);
        d.doors_open = Some(false);
        d.staggered_fire = Some(false);
        d.weapons = (0..6)
            .map(|i| Weapon {
                name: if i < 4 { "LASER REPEATER".into() } else { "MISSILE RACK".into() },
                powered: true,
                ready: i < 4 || t.rem_euclid(30.0) > 8.0,
                in_preset: i < 4,
            })
            .collect();
        d.weapon_preset = Some("GUNS".into());
        d.gimbals_locked = Some(t.rem_euclid(40.0) > 25.0);
        d.decoys = Some(12 - ((t / 15.0) as u32 % 13));
        d.noise = Some(6 - ((t / 30.0) as u32 % 7));
        d.power = POWER.iter().map(|(_, l)| (l.to_string(), true)).collect();
        d.annun = ANNUN.iter().map(|(_, l)| (l.to_string(), "NOMINAL".to_string())).collect();
        d.annun.insert("HIT".into(), if t.rem_euclid(20.0) < 3.0 { "MAJOR_FLASHING" } else { "NOMINAL" }.into());
        d.annun.insert("COOL".into(), if t.rem_euclid(45.0) > 35.0 { "MINOR_ON" } else { "NOMINAL" }.into());
        d.ifcs = ["CPLD", "ESP", "GSAFE", "LIMIT", "PROX"].iter().map(|k| (k.to_string(), true)).collect();
        d.breathable = Some(false);
        d.ext_temp = Some(-270.0 + 3.0 * (t / 50.0).sin());
        d.wp_name = Some("ARC-L1".into());
        d.wp_bearing = Some((318.0 + 25.0 * (t / 23.0).sin()).rem_euclid(360.0));
        d.hull = Some(0.94);
        d.shield_faces = vec![1.0, 0.8, 0.6 + 0.4 * (t / 11.0).sin().abs(), 1.0];
        d.shield = Some(d.shield_faces.iter().sum::<f64>() / 4.0);
        d.wp_range = Some(38.0 * (1.0 - t.rem_euclid(240.0) / 240.0) + 0.4);
    }
}

/// The weapons frame: settings (staggered fire, gimbals), the fire preset, each weapon, and countermeasures left.
fn read_weapons(guns: &Msg, d: &mut ShipData) {
    if guns.has("settings") {
        let set = guns.msg("settings");
        d.staggered_fire = Some(set.bool("staggered_fire"));
        if set.has_field_named("gimbals_locked") {
            d.gimbals_locked = Some(set.bool("gimbals_locked"));
        }
    }
    if guns.has_field_named("preset_name") {
        let name = guns.str("preset_name");
        d.weapon_preset =
            Some(if name.is_empty() { format!("PRESET {}", guns.f64("preset_index") as u32 + 1) } else { name });
    }
    if guns.has_field_named("weapons") {
        d.weapons = guns
            .msgs("weapons")
            .iter()
            .map(|w| Weapon {
                name: w.str("name"),
                powered: w.bool("is_powered"),
                ready: w.bool("ready_to_fire"),
                in_preset: w.bool("contained_in_preset"),
            })
            .collect();
    }
    if guns.has_field_named("countermeasures") {
        for cm in guns.msgs("countermeasures") {
            let amount = Some(cm.f64("amount").max(0.0) as u32);
            match cm.enum_name("type").as_str() {
                "DECOY" => d.decoys = amount,
                "NOISE" => d.noise = amount,
                _ => {}
            }
        }
    }
}

impl Telemetry for SimTelemetry {
    fn update(&mut self, dt: f64) {
        self.step(dt)
    }
    fn data(&self) -> &ShipData {
        &self.d
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A level from the game, such as hydrogen, as 0 to 1. Once anything above 1.5 is seen, it's a percentage.
#[derive(Default, Clone)]
pub struct Level {
    percent: bool,
}

impl Level {
    pub fn read(&mut self, v: f64) -> Option<f64> {
        if !v.is_finite() {
            return None;
        }
        if v > 1.5 {
            self.percent = true;
        }
        Some((if self.percent { v / 100.0 } else { v }).clamp(0.0, 1.0))
    }
}

/// A number the game does give: not a stand-in for "none" (it has sent the largest float for an altitude in space).
fn real(m: &Msg, name: &str) -> Option<f64> {
    (m.has_field_named(name) && m.has(name)).then(|| m.f64(name)).filter(|v| v.is_finite() && v.abs() < 1e30)
}

/// A gauge as 0 to 1, or None without a maximum.
fn gauge(m: &Msg, name: &str) -> Option<f64> {
    let g = m.msg(name);
    (m.has(name) && g.f64("max") > 0.0).then(|| (g.f64("current") / g.f64("max")).clamp(0.0, 1.0))
}

fn ratio(m: &Msg, name: &str) -> Option<f64> {
    real(m, name).map(|v| v.clamp(0.0, 1.0))
}

/// A name as the MFD shows it, or None if it's empty.
fn caps(name: String) -> Option<String> {
    Some(name.trim().to_uppercase()).filter(|n| !n.is_empty())
}

/// What 5.0 says about the ship: hull, shields, the master mode and the quantum drive.
fn read_ship_5(st: &Msg, d: &mut ShipData) {
    d.maker = caps(st.str("manufacturer"));
    d.hull = ratio(st, "health");
    if st.has("shields") {
        let sh = st.msg("shields");
        d.shield = ratio(&sh, "level");
        d.shield_faces = sh.floats("faces").into_iter().map(|v| v.clamp(0.0, 1.0)).collect();
    }
    if st.has("master_mode") {
        let m = st.msg("master_mode");
        d.master_mode = match m.enum_name("mode").as_str() {
            "NAVIGATION" => Some("NAV"),
            "SCM" => Some("SCM"),
            "STEALTH" => Some("STEALTH"),
            _ => None,
        }
        .map(|name| (name, m.bool("spooled")));
    }
    if st.has("quantum_travel") {
        let q = st.msg("quantum_travel");
        d.jump = Some(Jump {
            state: q.enum_name("state"),
            spool: ratio(&q, "spool_ratio").unwrap_or(0.0),
            calibration: ratio(&q, "calibration_ratio").unwrap_or(0.0),
            eta: real(&q, "eta_seconds").map(|s| s.max(0.0)),
        });
        if q.has("destination") {
            d.wp_name = caps(q.msg("destination").str("display_name"));
        }
        d.wp_range = real(&q, "remaining_distance_m").map(|m| m.max(0.0) / 1000.0);
    }
}

/// What 5.0 says about you: your seat's mode, where you are, CrimeStat, and how your body is doing.
fn read_you_5(act: &Msg, d: &mut ShipData) {
    let st = act.msg("state");
    if st.has("operator_mode") {
        d.operator_mode = Some(st.enum_name("operator_mode").replace('_', " "))
            .filter(|m| !["UNSPECIFIED", "INACTIVE"].contains(&m.as_str()));
    }
    if st.has("location") {
        let l = st.msg("location");
        d.place = l.msgs("hierarchy").iter().filter_map(|p| caps(p.str("display_name"))).collect();
        d.armistice = Some(l.bool("armistice_zone"));
        if l.has("jurisdiction") {
            d.jurisdiction = caps(l.msg("jurisdiction").str("display_name"));
        }
    }
    if st.has_field_named("crime_stat") {
        d.crime = Some(st.i64("crime_stat").max(0) as u32);
    }
    if act.has("vitals") {
        let v = act.msg("vitals");
        d.food = gauge(&v, "hunger");
        d.water = gauge(&v, "thirst");
        d.heart_rate = real(&v, "heart_rate").filter(|r| *r > 0.0);
        if v.has("body_temperature") {
            d.body_temp = real(&v.msg("body_temperature"), "current");
        }
    }
    if act.has("environment") {
        d.radiation = real(&act.msg("environment"), "ambient_radiation_rate");
    }
}

fn on_off(v: Option<bool>) -> &'static str {
    if v.unwrap_or(false) {
        "on"
    } else {
        "off"
    }
}

const READ_AGAIN_S: f64 = 0.5;

#[derive(Default)]
struct Says {
    nav: bool,
    quantum: bool,
    taken_over: bool,
}

pub struct LiveTelemetry {
    pub d: ShipData,
    game: Option<Arc<GameTelemetry>>,
    ships: Option<Arc<ShipList>>,
    named: HashMap<String, (String, Option<String>, Option<i64>)>,
    sim: SimTelemetry,
    moves_ship: Option<String>,
    moves_first: HashMap<&'static str, Option<String>>,
    moves_seen: HashSet<&'static str>,
    levels: [Level; 3],
    logged: Option<String>,
    role_logged: Option<String>,
    nav_left: f64,
    jump_left: f64,
    taken_left: f64,
    /// the frame self.d was read from, how long ago that was, and what it said that's kept for a moment (see hold)
    version: Option<u64>,
    read_ago: f64,
    says: Says,
}

impl LiveTelemetry {
    pub fn new(game: Option<Arc<GameTelemetry>>, ships: Option<Arc<ShipList>>) -> Self {
        let mut l = LiveTelemetry {
            d: ShipData::new(),
            game,
            ships,
            named: HashMap::new(),
            sim: SimTelemetry::new(),
            moves_ship: None,
            moves_first: HashMap::new(),
            moves_seen: HashSet::new(),
            levels: Default::default(),
            logged: None,
            role_logged: None,
            nav_left: 0.0,
            jump_left: 0.0,
            taken_left: 0.0,
            version: None,
            read_ago: 0.0,
            says: Says::default(),
        };
        l.update(0.0);
        l
    }
}

impl Telemetry for LiveTelemetry {
    fn forget_names(&mut self) {
        self.named.clear();
        self.version = None;
    }

    fn data(&self) -> &ShipData {
        &self.d
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn update(&mut self, dt: f64) {
        let g = match &self.game {
            Some(g) if g.live() => g.clone(),
            _ => {
                self.version = None;
                self.sim.update(dt);
                self.d = self.sim.d.clone();
                self.d.source = "SIM";
                self.d.live = false;
                self.nav_left = 0.0;
                self.jump_left = 0.0;
                self.taken_left = 0.0;
                return;
            }
        };
        // the game sends 20 frames a second and the MFDs may draw more often: each frame is only read once (and again
        // now and then, because a part that's stopped coming goes stale)
        let version = Some(g.version());
        self.read_ago += dt;
        if version != self.version || self.read_ago >= READ_AGAIN_S {
            self.version = version;
            self.read_ago = 0.0;
            self.read(&g);
        }
        self.hold(dt);
    }
}

impl LiveTelemetry {
    /// Read the latest frame into self.d.
    fn read(&mut self, g: &GameTelemetry) {
        let mut fresh = ShipData::new();
        fresh.source = "TLM";
        fresh.live = true;
        fresh.game_state = g.frame("game", STALE_S).and_then(|m| match m.enum_name("state").as_str() {
            "FRONT_END" => Some("MAIN MENU"),
            "LOADING" => Some("LOADING"),
            "IN_GAME" => Some("IN GAME"),
            _ => None,
        });
        fresh.contract = g.contract();
        let act = g.frame("actor", STALE_S);
        if let Some(act) = act.as_ref().filter(|a| a.has("state")) {
            let st = act.msg("state");
            let loco = st.enum_name("locomotion");
            fresh.on_foot = Some(loco == "ON_FOOT" || loco == "EVA");
            fresh.locomotion = Some(loco);
            if st.has_field_named("crew_role") {
                fresh.crew_role = Some(st.enum_name("crew_role"));
            }
            if fresh.crew_role != self.role_logged && fresh.locomotion.as_deref() == Some("SEATED") {
                self.role_logged = fresh.crew_role.clone();
                log::info!("crew role: {}", fresh.crew_role.as_deref().unwrap_or("None"));
            }
        }
        let seated = matches!(fresh.locomotion.as_deref(), None | Some("SEATED"));
        let veh = if seated { g.frame("vehicle", STALE_S) } else { None };
        if let Some(veh) = veh.filter(|v| v.has("state") && !v.msg("state").str("name").is_empty()) {
            let st = veh.msg("state");
            let (name, class) = (st.str("name"), st.str("class_name"));
            let raw = if name.is_empty() { class.clone() } else { name.clone() };
            if !self.named.contains_key(&raw) {
                if self.named.len() > 50 {
                    self.named.clear();
                }
                self.named.insert(raw.clone(), name_ship(self.ships.as_deref(), &name, &class));
            }
            let (s, a, e) = self.named[&raw].clone();
            fresh.ship = Some(s);
            fresh.ship_alias = a;
            fresh.eject_seats = e;
            fresh.lights = Some(st.bool("lights_enabled"));
            read_ship_5(&st, &mut fresh);
            if let Some(guns) = g.frame("weapons", STALE_S) {
                read_weapons(&guns, &mut fresh);
            }
            if st.has("doors") {
                let doors = st.msg("doors");
                let (lock, opened) = (doors.enum_name("lock_state"), doors.enum_name("open_state"));
                fresh.doors_locked = if lock == "UNSPECIFIED" { None } else { Some(lock == "LOCKED") };
                fresh.doors_open = if opened == "UNSPECIFIED" { None } else { Some(opened == "OPENED") };
            }
            if st.has("flight") {
                let fl = st.msg("flight");
                let ins = fl.msg("instruments");
                fresh.heading = Some(ins.f64("heading").rem_euclid(360.0));
                fresh.speed = Some(ins.f64("speed"));
                fresh.altitude = real(&ins, "altitude");
                fresh.radar_alt = real(&ins, "radar_altitude");
                fresh.air_density = real(&ins, "atmospheric_density");
                fresh.vsi = Some(ins.f64("vertical_speed_indicator"));
                fresh.h2 = self.levels[0].read(ins.f64("hydrogen_fuel"));
                fresh.qt = real(&ins, "quantum_fuel").and_then(|v| self.levels[1].read(v));
                if ins.has("g_meter") {
                    let gm = ins.msg("g_meter");
                    fresh.g = Some((gm.f64("current"), gm.f64("max")));
                }
                if ins.has("boost") {
                    let b = ins.msg("boost");
                    fresh.boost = Some((b.bool("engaged"), self.levels[2].read(b.f64("reserves"))));
                }
                let fs = fl.msg("state");
                fresh.landed = Some(fs.bool("is_landed"));
                if fs.has("gear") {
                    fresh.gear = Some(fs.enum_name("gear"));
                }
                if fs.has("vtol") {
                    fresh.vtol = Some(fs.enum_name("vtol"));
                }
                fresh.transform = if fs.has_field_named("transformation") && fs.has("transformation") {
                    Some(fs.enum_name("transformation"))
                } else {
                    None
                };
                let set = fl.msg("settings");
                fresh.light_amp = Some(set.bool("flight_light_amplification"));
                fresh.ifcs = IFCS.iter().map(|(f, l)| (l.to_string(), set.msg(f).bool("active"))).collect();
            }
            if st.has("power") {
                let p = st.msg("power");
                fresh.power = POWER.iter().map(|(f, l)| (l.to_string(), p.bool(f))).collect();
            }
            if st.has("annunciators") {
                let a = st.msg("annunciators");
                fresh.annun = ANNUN.iter().map(|(f, l)| (l.to_string(), a.enum_name(f))).collect();
            }
            if st.has("flight") {
                let set = st.msg("flight").msg("settings");
                let lim = set.msg("ifcs_speed_limiter");
                let (t, q) = flying_itself(
                    lim.bool("enabled"),
                    lim.bool("active"),
                    set.msg("ifcs_esp").bool("active"),
                    fresh.annun.get("QTM").map(|s| s.as_str()),
                );
                fresh.taken_over = t;
                // 5.0 says it outright; before that, it has to be worked out
                fresh.quantum = fresh.jump.as_ref().map(|j| j.state == "TRAVELING").unwrap_or(q);
                let line = format!(
                    "{}, jump: {}, the game flying it: {}, thrusters {}, light {}, shields {}, quantum drive light {}, ESP {}/{}, limiter {}/{} (setting/now)",
                    fresh.ship.as_deref().unwrap_or("None"), if fresh.quantum { "yes" } else { "no" }, if t { "yes" } else { "no" },
                    on_off(fresh.power.get("THR").copied()), fresh.annun.get("THR").map(|s| s.as_str()).unwrap_or("None"),
                    on_off(fresh.power.get("SHLD").copied()), fresh.annun.get("QTM").map(|s| s.as_str()).unwrap_or("None"),
                    on_off(Some(set.msg("ifcs_esp").bool("enabled"))), on_off(Some(set.msg("ifcs_esp").bool("active"))),
                    on_off(Some(lim.bool("enabled"))), on_off(Some(lim.bool("active"))));
                if Some(&line) != self.logged.as_ref() {
                    log::info!("flight state: {line}");
                    self.logged = Some(line);
                }
            }
            if fresh.ship != self.moves_ship {
                self.moves_ship = fresh.ship.clone();
                self.moves_seen.clear();
                self.moves_first.clear();
            }
            for part in ["vtol", "transform"] {
                let value = fresh.part(part).cloned();
                match self.moves_first.get(part) {
                    None | Some(None) => {
                        self.moves_first.insert(part, value.clone());
                    }
                    Some(Some(first)) => {
                        if value.is_some() && value.as_ref() != Some(first) {
                            self.moves_seen.insert(part);
                        }
                    }
                }
                if !self.moves_seen.contains(part) {
                    fresh.set_part(part, None);
                }
            }
        }
        if let Some(act) = &act {
            read_you_5(act, &mut fresh);
            if act.has("environment") {
                let env = act.msg("environment");
                fresh.breathable = Some(env.bool("breathable_atmosphere"));
                fresh.ext_temp = Some(env.f64("external_temperature"));
            }
            if act.has("vitals") {
                let v = act.msg("vitals");
                fresh.health = gauge(&v, "health");
                fresh.oxygen = gauge(&v, "oxygen");
            }
        }
        let nav = match fresh.master_mode {
            Some((mode, _)) => mode == "NAV",
            None => fresh.annun.get("QTM").map(|s| s.as_str()) == Some("NOMINAL"),
        };
        self.says = Says { nav, quantum: fresh.quantum, taken_over: fresh.taken_over };
        self.d = fresh;
    }

    /// Some things are kept for a moment after the game stops saying them, so they don't flicker.
    fn hold(&mut self, dt: f64) {
        let left = |said: bool, applies: bool, hold: f64, left: f64| match (said, applies) {
            (true, _) => hold,
            (false, true) => (left - dt).max(0.0),
            (false, false) => 0.0,
        };
        let (says, d) = (&self.says, &mut self.d);
        self.nav_left = left(says.nav, !d.annun.is_empty(), NAV_HOLD_S, self.nav_left);
        self.jump_left = left(says.quantum, d.ship.is_some(), JUMP_HOLD_S, self.jump_left);
        self.taken_left = left(says.taken_over, d.ship.is_some(), JUMP_HOLD_S, self.taken_left);
        d.nav = self.nav_left > 0.0;
        d.quantum = self.jump_left > 0.0;
        d.taken_over = self.taken_left > 0.0;
    }
}
