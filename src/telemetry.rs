//! Ship data for the pages: live from the game's telemetry stream when it is running, otherwise simulated so the
//! pages still show something sensible. `source` says which ("TLM" live, "SIM" simulated).
use crate::gamelog::pretty_ship;
use crate::sctelemetry::{GameTelemetry, STALE_S};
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
            _ => {}
        }
    }

    /// True while landing gear, VTOL or the ship's transform is moving. Never in quantum travel.
    pub fn transit_of(&self, key: &str) -> bool {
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
        d.wp_range = Some(38.0 * (1.0 - t.rem_euclid(240.0) / 240.0) + 0.4);
    }
}

/// The weapons frame: settings (staggered fire, gimbals), the fire preset, each weapon, and countermeasures left.
fn read_weapons(guns: &crate::proto::Msg, d: &mut ShipData) {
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

fn on_off(v: Option<bool>) -> &'static str {
    if v.unwrap_or(false) {
        "on"
    } else {
        "off"
    }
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
        };
        l.update(0.0);
        l
    }
}

impl Telemetry for LiveTelemetry {
    fn forget_names(&mut self) {
        self.named.clear();
    }

    fn data(&self) -> &ShipData {
        &self.d
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn update(&mut self, dt: f64) {
        self.sim.update(dt);
        let g = match &self.game {
            Some(g) if g.live() => g.clone(),
            _ => {
                self.d = self.sim.d.clone();
                self.d.source = "SIM";
                self.d.live = false;
                self.nav_left = 0.0;
                self.jump_left = 0.0;
                self.taken_left = 0.0;
                return;
            }
        };
        let mut fresh = ShipData::new();
        fresh.source = "TLM";
        fresh.live = true;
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
                fresh.altitude = Some(ins.f64("altitude"));
                fresh.radar_alt = Some(ins.f64("radar_altitude"));
                fresh.vsi = Some(ins.f64("vertical_speed_indicator"));
                fresh.h2 = self.levels[0].read(ins.f64("hydrogen_fuel"));
                fresh.qt = self.levels[1].read(ins.f64("quantum_fuel"));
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
                fresh.quantum = q;
                let line = format!(
                    "{}, jump: {}, the game flying it: {}, thrusters {}, light {}, shields {}, quantum drive light {}, ESP {}/{}, limiter {}/{} (setting/now)",
                    fresh.ship.as_deref().unwrap_or("None"), if q { "yes" } else { "no" }, if t { "yes" } else { "no" },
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
            if act.has("environment") {
                let env = act.msg("environment");
                fresh.breathable = Some(env.bool("breathable_atmosphere"));
                fresh.ext_temp = Some(env.f64("external_temperature"));
            }
            if act.has("vitals") {
                let v = act.msg("vitals");
                if v.has("health") && v.msg("health").f64("max") != 0.0 {
                    fresh.health = Some(v.msg("health").f64("current") / v.msg("health").f64("max"));
                }
                if v.has("oxygen") && v.msg("oxygen").f64("max") != 0.0 {
                    fresh.oxygen = Some(v.msg("oxygen").f64("current") / v.msg("oxygen").f64("max"));
                }
            }
        }
        if fresh.annun.get("QTM").map(|s| s.as_str()) == Some("NOMINAL") {
            self.nav_left = NAV_HOLD_S;
        } else if !fresh.annun.is_empty() {
            self.nav_left = (self.nav_left - dt).max(0.0);
        } else {
            self.nav_left = 0.0;
        }
        fresh.nav = self.nav_left > 0.0;
        if fresh.quantum {
            self.jump_left = JUMP_HOLD_S;
        } else {
            self.jump_left = if fresh.ship.is_some() { (self.jump_left - dt).max(0.0) } else { 0.0 };
        }
        fresh.quantum = self.jump_left > 0.0;
        if fresh.taken_over {
            self.taken_left = JUMP_HOLD_S;
        } else {
            self.taken_left = if fresh.ship.is_some() { (self.taken_left - dt).max(0.0) } else { 0.0 };
        }
        fresh.taken_over = self.taken_left > 0.0;
        self.d = fresh;
    }
}
