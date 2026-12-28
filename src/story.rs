//! What's going on, from the ship's telemetry: which moment of a flight this is (parked, landing, in a jump...), and what
//! has just happened and why. The FLY, SHIP and FIGHT views choose their page by the moment, and their bottom line tells
//! the events. Nothing here draws, and it costs a few comparisons a frame.
use crate::telemetry::ShipData;
use std::collections::VecDeque;

/// A moment has to last this long before a page changes for it, so nothing flickers.
pub const SETTLE_S: f64 = 2.0;
/// You're under attack for this long after the last hit or missile.
pub const ATTACK_S: f64 = 20.0;
/// Below this, with the gear down, height matters more than speed.
const LOW_M: f64 = 1500.0;
/// Climbing or sinking faster than this (m/s) is taking off or landing.
const MOVING_MS: f64 = 0.5;
/// A change of shields this soon after the master mode changed is because of it.
const MODE_S: f64 = 12.0;
pub const HULL_LOW: f64 = 0.5;
const KEPT: usize = 16;

// which views an event is for
pub const FLY: u8 = 1;
pub const SHIP: u8 = 2;
pub const FIGHT: u8 = 4;
const ALL: u8 = FLY | SHIP | FIGHT;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Moment {
    /// the game says nothing about a ship or about you
    #[default]
    Waiting,
    Parked,
    TakeOff,
    Cruise,
    /// the quantum drive is spooling and aligning
    Jump,
    Travel,
    Landing,
    Foot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Calm,
    Info,
    Warn,
    Alert,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: f64,
    pub level: Level,
    pub icon: &'static str,
    pub title: String,
    pub why: String,
    who: u8,
}

/// What the last frame said, to notice what changes.
#[derive(Default)]
struct Seen {
    ship: Option<String>,
    gear: Option<bool>,
    vtol: Option<bool>,
    transform: Option<bool>,
    lights: Option<bool>,
    light_amp: Option<bool>,
    locked: Option<bool>,
    open: Option<bool>,
    stagger: Option<bool>,
    gimbals: Option<bool>,
    engines: Option<bool>,
    shields: Option<bool>,
    guns: Option<bool>,
    landed: Option<bool>,
    traveling: Option<bool>,
    decoupled: Option<bool>,
    nav: Option<bool>,
    decoys: Option<u32>,
    noise: Option<u32>,
    faces: Vec<bool>,
    seat: Option<String>,
}

/// The same, for what stays when you leave the ship.
#[derive(Default)]
struct SeenYou {
    foot: Option<bool>,
    armistice: Option<bool>,
    crime: Option<u32>,
    contract: Option<(String, u32)>,
}

#[derive(Default)]
pub struct Story {
    pub moment: Moment,
    next: Moment,
    since: f64,
    /// when you were last hit, or a missile last came
    attacked_at: Option<f64>,
    hit_lit: bool,
    mode_at: Option<f64>,
    seen: Seen,
    you: SeenYou,
    events: VecDeque<Event>,
    /// how far the jump you're in was when it began (km), and the most decoys and noise this ship has had
    pub jump_from: Option<f64>,
    pub most: (u32, u32),
}

/// The new value, if it's known and isn't the last known one.
fn changed<T: Copy + PartialEq>(last: &mut Option<T>, now: Option<T>) -> Option<T> {
    let now = now?;
    let was = last.replace(now);
    (was.is_some() && was != Some(now)).then_some(now)
}

/// A moving part: down, up, or None while it moves.
fn settled(part: Option<&String>) -> Option<bool> {
    match part?.as_str() {
        "DEPLOYED" => Some(true),
        "RETRACTED" => Some(false),
        _ => None,
    }
}

/// The shield faces' names, in the order the game gives them.
pub fn face_names(n: usize) -> &'static [&'static str] {
    match n {
        1 => &["SHIELD"],
        2 => &["FRONT SHIELD", "BACK SHIELD"],
        _ => &["FRONT SHIELD", "BACK SHIELD", "LEFT SHIELD", "RIGHT SHIELD"],
    }
}

fn percent(v: Option<f64>) -> String {
    v.map(|v| format!("{:.0}%", v * 100.0)).unwrap_or_else(|| "--".into())
}

pub fn gear_down(d: &ShipData) -> bool {
    matches!(d.gear.as_deref(), Some("DEPLOYED" | "DEPLOYING"))
}

/// The moment these numbers are of. `last` settles it when the ship is neither climbing nor sinking.
fn read(d: &ShipData, last: Moment) -> Moment {
    if d.on_foot == Some(true) {
        return Moment::Foot;
    }
    if d.ship.is_none() {
        return Moment::Waiting;
    }
    match d.jump.as_ref().map(|j| j.state.as_str()) {
        Some("TRAVELING") => return Moment::Travel,
        Some("ALIGNING") => return Moment::Jump,
        _ if d.quantum => return Moment::Travel,
        _ => {}
    }
    if d.landed == Some(true) {
        return Moment::Parked;
    }
    if !gear_down(d) || d.radar_alt.is_none_or(|a| a > LOW_M) {
        return Moment::Cruise;
    }
    match (d.vsi.unwrap_or(0.0), last) {
        (v, _) if v > MOVING_MS => Moment::TakeOff,
        (v, _) if v < -MOVING_MS => Moment::Landing,
        (_, Moment::Parked | Moment::TakeOff) => Moment::TakeOff,
        _ => Moment::Landing,
    }
}

impl Story {
    /// Forget everything: the next frame isn't a change.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn tell(&mut self, at: f64, level: Level, icon: &'static str, title: &str, why: &str, who: u8) {
        if self.events.len() >= KEPT {
            self.events.pop_front();
        }
        self.events.push_back(Event { at, level, icon, title: title.into(), why: why.into(), who });
    }

    /// The last event for a view.
    pub fn last(&self, who: u8) -> Option<&Event> {
        self.events.iter().rev().find(|e| e.who & who != 0)
    }

    pub fn attacked(&self, t: f64) -> bool {
        self.attacked_at.is_some_and(|at| (0.0..ATTACK_S).contains(&(t - at)))
    }

    /// Seconds since you were last hit, or a missile last came.
    pub fn since_attack(&self, t: f64) -> f64 {
        self.attacked_at.map(|at| t - at).unwrap_or(f64::INFINITY)
    }

    /// Follow the ship. hit and missile are the ship's warning lights.
    pub fn update(&mut self, d: &ShipData, t: f64, hit: bool, missile: bool) {
        let now = read(d, self.next);
        if now != self.next {
            (self.next, self.since) = (now, t);
        }
        if self.moment == Moment::Waiting || t - self.since >= SETTLE_S {
            self.moment = self.next;
        }
        if hit || missile {
            self.attacked_at = Some(t);
        }
        self.follow_you(d, t);
        if d.ship != self.seen.ship {
            self.seen = Seen { ship: d.ship.clone(), ..Seen::default() };
            self.mode_at = None;
            self.most = (0, 0);
        }
        self.most = (self.most.0.max(d.decoys.unwrap_or(0)), self.most.1.max(d.noise.unwrap_or(0)));
        self.jump_from = match now {
            Moment::Travel => d.wp_range.map(|r| r.max(self.jump_from.unwrap_or(0.0))).or(self.jump_from),
            _ => None,
        };
        if d.ship.is_some() {
            self.follow_ship(d, t);
            if hit && !self.hit_lit {
                let why = format!("Shields {}, hull {}", percent(d.shield), percent(d.hull));
                self.tell(t, Level::Alert, "warn", "HIT", &why, ALL);
            }
        }
        self.hit_lit = hit;
    }

    /// Something you switch: it's on or off, and the ship said so.
    #[allow(clippy::too_many_arguments)]
    fn switched(&mut self, t: f64, now: Option<bool>, icon: &'static str, on: &str, off: &str, who: u8) {
        if let Some(v) = now {
            self.tell(t, Level::Calm, icon, if v { on } else { off }, "Confirmed by the ship", who);
        }
    }

    fn follow_ship(&mut self, d: &ShipData, t: f64) {
        let s = &mut self.seen;
        let mode = d.master_mode.filter(|m| m.1).map(|m| m.0 == "NAV");
        let nav = changed(&mut s.nav, mode);
        let gear = changed(&mut s.gear, settled(d.gear.as_ref()));
        let vtol = changed(&mut s.vtol, settled(d.vtol.as_ref()));
        let transform = changed(&mut s.transform, settled(d.transform.as_ref()));
        let lights = changed(&mut s.lights, d.lights);
        let amp = changed(&mut s.light_amp, d.light_amp);
        let locked = changed(&mut s.locked, d.doors_locked);
        let open = changed(&mut s.open, d.doors_open);
        let stagger = changed(&mut s.stagger, d.staggered_fire);
        let gimbals = changed(&mut s.gimbals, d.gimbals_locked);
        let engines = changed(&mut s.engines, d.state_of("engines"));
        let shields = changed(&mut s.shields, d.state_of("shields"));
        let guns = changed(&mut s.guns, d.state_of("weapons"));
        let landed = changed(&mut s.landed, d.landed);
        let traveling = changed(&mut s.traveling, d.jump.as_ref().map(|j| j.state == "TRAVELING"));
        // the game changes the assists itself in a jump, so that isn't you
        let coupled = if d.taken_over || d.quantum { None } else { d.ifcs.get("CPLD").map(|c| !c) };
        let decoupled = changed(&mut s.decoupled, coupled);
        let (decoys, noise) = (s.decoys, s.noise);
        (s.decoys, s.noise) = (d.decoys, d.noise);
        let down: Vec<bool> = d.shield_faces.iter().map(|f| *f <= 0.02).collect();
        let lost = (d.state_of("shields") == Some(true) && s.faces.len() == down.len())
            .then(|| down.iter().zip(&s.faces).position(|(now, was)| *now && !was))
            .flatten();
        s.faces = down;
        let seat = (s.seat != d.operator_mode).then(|| s.seat.clone());
        if seat.is_some() {
            s.seat = d.operator_mode.clone();
        }

        self.switched(t, amp, "eye", "NIGHT VISION ON", "NIGHT VISION OFF", FLY);
        self.switched(t, lights, "lights", "LIGHTS ON", "LIGHTS OFF", FLY);
        self.switched(t, stagger, "stagger", "STAGGERED FIRE", "ALL GUNS TOGETHER", FIGHT);
        self.switched(t, gimbals, "gimbal", "GIMBALS LOCKED", "GIMBALS FREE", FIGHT);
        self.switched(t, decoupled, "thr", "DECOUPLED", "COUPLED", FLY);
        self.switched(t, open, "doors", "DOORS OPEN", "DOORS CLOSED", SHIP);
        self.switched(t, locked, "lock", "DOORS LOCKED", "DOORS UNLOCKED", SHIP);
        self.switched(t, transform, "xfrm", "WINGS DEPLOYED", "WINGS FOLDED", FLY);
        self.switched(t, vtol, "vtol", "VTOL ON", "VTOL OFF", FLY);
        self.switched(t, gear, "gear", "GEAR DOWN", "GEAR UP", FLY);
        if let (Some(_), Some(mode)) = (seat, &d.operator_mode) {
            self.tell(t, Level::Calm, "info", &format!("{mode} MODE"), "Your seat's mode changed", FLY | FIGHT);
        }
        if let (Some(was), Some(left)) = (decoys, d.decoys.filter(|n| Some(*n) < decoys)) {
            let gone = if was - left > 1 { "DECOYS AWAY" } else { "DECOY AWAY" };
            self.tell(t, Level::Calm, "decoy", gone, &format!("{left} left"), FIGHT);
        }
        if let Some(left) = d.noise.filter(|n| Some(*n) < noise) {
            self.tell(t, Level::Calm, "noise", "NOISE AWAY", &format!("{left} left"), FIGHT);
        }
        match engines {
            Some(true) => self.tell(t, Level::Calm, "thr", "ENGINES ON", "Confirmed by the ship", FLY | SHIP),
            Some(false) => self.tell(t, Level::Calm, "thr", "ENGINES OFF", "Confirmed by the ship", FLY | SHIP),
            None => {}
        }
        match nav {
            Some(true) => self.tell(t, Level::Calm, "nav", "NAV MODE", "For travel: jumps work, guns don't", ALL),
            Some(false) => self.tell(t, Level::Calm, "nav", "SCM MODE", "For fighting: guns and shields work", ALL),
            None => {}
        }
        if nav.is_some() {
            self.mode_at = Some(t);
        }
        let by_mode = self.mode_at.is_some_and(|at| t - at < MODE_S) || d.master_mode.is_some_and(|m| !m.1);
        let guns_off = d.state_of("weapons") == Some(false);
        match (shields, d.nav) {
            (Some(false), true) => {
                let title = if guns_off { "SHIELDS AND GUNS OFF" } else { "SHIELDS OFF" };
                self.tell(t, Level::Calm, "shield", title, "Normal: they stop in NAV mode", ALL);
            }
            (Some(true), false) if by_mode => {
                self.tell(t, Level::Calm, "shield", "SHIELDS BACK", "Mode changed to SCM", ALL);
            }
            (Some(v), _) => {
                self.switched(t, Some(v), "shield", "SHIELDS ON", "SHIELDS OFF", SHIP | FIGHT);
            }
            (None, true) if guns == Some(false) && d.state_of("shields") == Some(true) => {
                self.tell(t, Level::Calm, "wpn", "GUNS OFF", "Normal: they stop in NAV mode", SHIP | FIGHT);
            }
            (None, false) if !by_mode => self.switched(t, guns, "wpn", "GUNS ON", "GUNS OFF", SHIP | FIGHT),
            _ => {}
        }
        if let Some(face) = lost {
            let name = face_names(d.shield_faces.len()).get(face).copied().unwrap_or("SHIELD");
            self.tell(t, Level::Warn, "shield", &format!("{name} DOWN"), "Keep that side away from them", SHIP | FIGHT);
        }
        match landed {
            Some(true) => self.tell(t, Level::Calm, "gear", "LANDED", "Confirmed by the ship", FLY | SHIP),
            Some(false) => self.tell(t, Level::Calm, "vtol", "OFF THE GROUND", "Gear up once you're clear", FLY),
            None => {}
        }
        match traveling {
            Some(true) => {
                self.tell(t, Level::Calm, "qt", "JUMP STARTED", "Shields and guns come back in SCM", ALL);
            }
            Some(false) => {
                let why = d.place.last().map(|p| format!("You're near {p}")).unwrap_or("The drive is cooling".into());
                self.tell(t, Level::Calm, "qt", "JUMP DONE", &why, ALL);
            }
            None => {}
        }
    }

    /// What's about you rather than the ship: your seat, the law, and your contract.
    fn follow_you(&mut self, d: &ShipData, t: f64) {
        if !d.live {
            return;
        }
        if let Some(foot) = changed(&mut self.you.foot, d.on_foot) {
            let (title, why) = if foot {
                ("OUT OF THE SEAT", "These pages are about you now".to_string())
            } else {
                ("IN THE SEAT", d.ship.clone().unwrap_or("The ship's pages are back".into()))
            };
            self.tell(t, Level::Calm, "foot", title, &why, ALL);
        }
        match changed(&mut self.you.armistice, d.armistice) {
            Some(true) => self.tell(t, Level::Calm, "shield", "ARMISTICE ZONE", "Weapons don't work here", FLY | FIGHT),
            Some(false) => self.tell(t, Level::Calm, "shield", "LEFT ARMISTICE", "Weapons work again", FLY | FIGHT),
            None => {}
        }
        match changed(&mut self.you.crime, d.crime) {
            Some(0) => self.tell(t, Level::Calm, "star", "CRIMESTAT 0", "Nobody is looking for you", ALL),
            Some(n) => {
                let why = d.jurisdiction.as_ref().map(|j| format!("You're wanted: {j}")).unwrap_or("Wanted".into());
                self.tell(t, Level::Warn, "star", &format!("CRIMESTAT {n}"), &why, ALL);
            }
            None => {}
        }
        let same = match (&self.you.contract, &d.contract) {
            (Some((title, done)), Some(c)) => *title == c.title && *done == c.done,
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            let was = self.you.contract.take();
            self.you.contract = d.contract.as_ref().map(|c| (c.title.clone(), c.done));
            if let (Some((title, done)), Some(c)) = (was, &d.contract) {
                if title == c.title && c.done > done && c.total > 0 {
                    let why =
                        if c.done >= c.total { "That was the last one" } else { "The next one is on FLY, on foot" };
                    let what = format!("STEP {} OF {} DONE", c.done, c.total);
                    self.tell(t, Level::Calm, "accept", &what, why, FLY);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flying() -> ShipData {
        let mut d = ShipData::new();
        d.live = true;
        d.ship = Some("RSI ZEUS CL".into());
        d.on_foot = Some(false);
        d.landed = Some(false);
        d.gear = Some("RETRACTED".into());
        d.power = ["PWR", "THR", "WPN", "SHLD", "EMIT"].iter().map(|k| (k.to_string(), true)).collect();
        d.shield_faces = vec![1.0; 4];
        d.master_mode = Some(("SCM", true));
        d.radar_alt = Some(400.0);
        d
    }

    fn run(s: &mut Story, d: &ShipData, from: f64, secs: f64) -> f64 {
        let mut t = from;
        while t < from + secs {
            t += 0.1;
            s.update(d, t, false, false);
        }
        t
    }

    #[test]
    fn a_flight() {
        let (mut s, mut d) = (Story::default(), flying());
        (d.landed, d.gear) = (Some(true), Some("DEPLOYED".into()));
        let t = run(&mut s, &d, 0.0, 0.1);
        assert_eq!(s.moment, Moment::Parked, "the first one is straight away");
        (d.landed, d.vsi) = (Some(false), Some(4.0));
        let t = run(&mut s, &d, t, 1.5);
        assert_eq!(s.moment, Moment::Parked, "a page waits for a moment to last");
        let t = run(&mut s, &d, t, 1.0);
        assert_eq!(s.moment, Moment::TakeOff);
        d.vsi = Some(0.0);
        let t = run(&mut s, &d, t, 5.0);
        assert_eq!(s.moment, Moment::TakeOff, "hovering is still taking off");
        d.gear = Some("RETRACTED".into());
        let t = run(&mut s, &d, t, 3.0);
        assert_eq!((s.moment, s.last(FLY).unwrap().title.as_str()), (Moment::Cruise, "GEAR UP"));
        d.jump = Some(crate::telemetry::Jump { state: "ALIGNING".into(), ..Default::default() });
        let t = run(&mut s, &d, t, 3.0);
        assert_eq!(s.moment, Moment::Jump);
        d.jump.as_mut().unwrap().state = "TRAVELING".into();
        let t = run(&mut s, &d, t, 3.0);
        assert_eq!((s.moment, s.last(FIGHT).unwrap().title.as_str()), (Moment::Travel, "JUMP STARTED"));
        d.jump.as_mut().unwrap().state = "COOLDOWN".into();
        (d.gear, d.vsi) = (Some("DEPLOYED".into()), Some(-3.0));
        let t = run(&mut s, &d, t, 3.0);
        assert_eq!(s.moment, Moment::Landing);
        d.radar_alt = None; // in space there's no height to show
        let t = run(&mut s, &d, t, 3.0);
        assert_eq!(s.moment, Moment::Cruise);
        (d.ship, d.on_foot) = (None, Some(true));
        run(&mut s, &d, t, 3.0);
        assert_eq!((s.moment, s.last(SHIP).unwrap().title.as_str()), (Moment::Foot, "OUT OF THE SEAT"));
    }

    #[test]
    fn a_short_moment_changes_nothing() {
        let (mut s, mut d) = (Story::default(), flying());
        let mut t = run(&mut s, &d, 0.0, 1.0);
        for _ in 0..5 {
            d.landed = Some(true);
            t = run(&mut s, &d, t, 1.0);
            d.landed = Some(false);
            t = run(&mut s, &d, t, 1.0);
            assert_eq!(s.moment, Moment::Cruise);
        }
    }

    #[test]
    fn events_say_why() {
        let (mut s, mut d) = (Story::default(), flying());
        let t = run(&mut s, &d, 0.0, 1.0);
        assert!(s.last(ALL).is_none(), "nothing has changed yet");
        // NAV mode turns the shields and guns off
        (d.master_mode, d.nav) = (Some(("NAV", true)), true);
        d.power.insert("SHLD".into(), false);
        d.power.insert("WPN".into(), false);
        let t = run(&mut s, &d, t, 1.0);
        let e = s.last(SHIP).unwrap();
        assert_eq!((e.title.as_str(), e.level), ("SHIELDS AND GUNS OFF", Level::Calm));
        assert!(e.why.starts_with("Normal"));
        // and SCM brings them back
        (d.master_mode, d.nav) = (Some(("SCM", true)), false);
        d.power.insert("SHLD".into(), true);
        d.power.insert("WPN".into(), true);
        let t = run(&mut s, &d, t, 1.0);
        assert_eq!(s.last(FIGHT).unwrap().title, "SHIELDS BACK");
        // switched off by hand
        let t = run(&mut s, &d, t, MODE_S);
        d.power.insert("SHLD".into(), false);
        let t = run(&mut s, &d, t, 1.0);
        assert_eq!(s.last(FIGHT).unwrap().why, "Confirmed by the ship");
        d.power.insert("SHLD".into(), true);
        let t = run(&mut s, &d, t, 1.0);
        d.shield_faces[2] = 0.0;
        d.decoys = Some(12);
        let t = run(&mut s, &d, t, 1.0);
        assert_eq!(s.last(SHIP).unwrap().title, "LEFT SHIELD DOWN");
        d.decoys = Some(11);
        let t = run(&mut s, &d, t, 1.0);
        assert_eq!(
            (s.last(FIGHT).unwrap().title.as_str(), s.last(FIGHT).unwrap().why.as_str()),
            ("DECOY AWAY", "11 left")
        );
        // another ship isn't a change
        let before = s.last(ALL).cloned();
        (d.ship, d.gear) = (Some("ORIGIN 325A".into()), Some("DEPLOYED".into()));
        run(&mut s, &d, t, 1.0);
        assert_eq!(s.last(ALL).cloned(), before);
    }

    #[test]
    fn an_attack_lasts_a_while_and_ends() {
        let (mut s, d) = (Story::default(), flying());
        s.update(&d, 1.0, false, false);
        assert!(!s.attacked(1.0));
        s.update(&d, 2.0, true, false);
        assert!(s.attacked(3.0) && s.attacked(2.0 + ATTACK_S - 0.1) && !s.attacked(2.0 + ATTACK_S));
        assert_eq!(s.last(FLY).unwrap().title, "HIT");
        s.update(&d, 60.0, false, true);
        assert!(s.attacked(61.0));
    }

    #[test]
    fn a_contract_step() {
        let (mut s, mut d) = (Story::default(), flying());
        d.contract = Some(crate::sctelemetry::Contract {
            title: "Supplies".into(),
            giver: String::new(),
            objective: String::new(),
            done: 1,
            total: 4,
            ends_at: None,
        });
        let t = run(&mut s, &d, 0.0, 1.0);
        d.contract.as_mut().unwrap().done = 2;
        run(&mut s, &d, t, 1.0);
        assert_eq!(s.last(FLY).unwrap().title, "STEP 2 OF 4 DONE");
    }
}
