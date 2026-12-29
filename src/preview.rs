//! The editor's live preview: the app's own drawing code, with a made-up ship.
//!
//! It can't send keys (the key sender is replaced by one that only writes down what it's asked to send). It has no
//! window, and doesn't use game controllers, the MFD's screen or lights, Star Citizen's files or telemetry, or the
//! internet. It never saves settings. Everything here is used from one thread.
use crate::alerts;
use crate::app::{self, App, GLOW_MAX, HIT_HOLD_S, PANEL_GUARD_S};
use crate::canvas::{Blend, Rect, Surface};
use crate::config;
use crate::core::{Args, PageId, Stopwatch};
use crate::effects::{self, DEAD_STATIC_S};
use crate::gamelog::GameLogState;
use crate::hangar::HState;
use crate::keys::Recorder;
use crate::layout;
use crate::pages::{button_id, Page, ShipPage};
use crate::panel;
use crate::render::{apply_glow, inner_anchor, inner_edge_point, inner_lift, osb_anchor, osb_edge_point, rnd};
use crate::styles;
use crate::telemetry::{ShipData, Telemetry};
use crate::util::{self, Json};
use crate::widgets;
use base64::Engine;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};

/// how long the made-up ship's gear and VTOL take to move
const MOVE_S: f64 = 3.0;
/// let go of a button if the browser never says it was released
const MAX_DOWN_S: f64 = 10.0;
const SYSTEMS: [&str; 9] = ["PWR", "THR", "WPN", "SHLD", "COOL", "RADR", "LIFE", "GRAV", "EMIT"];
const SWITCHES: [&str; 8] =
    ["lights", "light_amp", "doors_locked", "doors_open", "staggered_fire", "gimbals_locked", "landed", "nav_mode"];
/// how long the startup and power-down animations last
const POWER_DOWN_S: f64 = 1.6;
const SIGNAL_LOST_S: f64 = 5.0;

fn power_of(state: &str) -> Option<&'static [&'static str]> {
    match state {
        "weapons" => Some(&["WPN"]),
        "engines" => Some(&["THR"]),
        "shields" => Some(&["SHLD", "EMIT"]),
        _ => None,
    }
}

fn normal_lights() -> BTreeMap<String, String> {
    ["PWR", "WPN", "THR", "SHLD", "COOL", "RADR"].iter().map(|n| (n.to_string(), "NOMINAL".to_string())).collect()
}

/// id, title, and what kind of button it needs ("" = none)
pub const SITUATIONS: [(&str, &str, &str); 21] = [
    ("flying", "Flying", ""),
    ("gear", "Gear moving", "gear"),
    ("vtol", "VTOL moving", "vtol"),
    ("landed", "Landed", ""),
    ("second_press", "Second press", "off"),
    ("turrets", "Turret menu", "menu"),
    ("eject", "Eject", "always"),
    ("hit", "HIT", ""),
    ("missile", "Missile", ""),
    ("warnings", "Warnings", ""),
    ("powered_down", "Powered down", ""),
    ("nav", "NAV mode", ""),
    ("quantum", "Quantum travel", ""),
    ("on_foot", "On foot", ""),
    ("seat", "Sitting down", ""),
    ("ship_power", "Ship power", ""),
    ("death", "Death", ""),
    ("hangar", "Hangar closing", ""),
    ("inactive", "Game not active", ""),
    ("startup", "Startup animation", ""),
    ("closing", "Star Citizen closes", ""),
];

/// Telemetry for a ship that doesn't exist. Buttons with a status light switch its systems on and off.
pub struct MadeUpShip {
    d: ShipData,
    /// "gear" or "vtol" -> seconds left
    moving: BTreeMap<String, f64>,
}

impl MadeUpShip {
    pub fn new() -> Self {
        let mut s = MadeUpShip { d: ShipData::new(), moving: BTreeMap::new() };
        s.reset();
        s
    }

    #[cfg(test)]
    pub fn set_speed(&mut self, v: f64) {
        self.d.speed = Some(v);
    }

    /// The ship's data, to change for a test.
    #[cfg(test)]
    pub fn data_mut(&mut self) -> &mut ShipData {
        &mut self.d
    }

    /// Another ship, for the pictures of the `screens` test: fighting, or on its way somewhere.
    #[cfg(test)]
    pub fn named(&mut self, ship: &str, maker: &str, scene: &str) {
        self.d.ship = Some(ship.into());
        self.d.maker = Some(maker.into());
        if scene == "jump" {
            self.travel();
            self.d.speed = Some(1204.0);
        } else {
            self.d.shield_faces = vec![1.0, 0.95, 0.22, 0.75];
            self.d.annun.insert("SHLD".into(), "MINOR".into());
            self.d.power.insert("LIFE".into(), false);
            self.d.armistice = Some(false);
            self.d.jurisdiction = Some("UEE".into());
        }
    }

    pub fn reset(&mut self) {
        let d = &mut self.d;
        d.ship = Some("RSI ZEUS CL".into());
        d.locomotion = Some("SEATED".into());
        d.on_foot = Some(false);
        d.live = true;
        d.source = "TLM";
        d.landed = Some(false);
        d.breathable = Some(false);
        d.ext_temp = Some(-52.0);
        d.nav = false;
        d.quantum = false;
        d.taken_over = false;
        d.gear = Some("RETRACTED".into());
        d.vtol = Some("RETRACTED".into());
        d.transform = Some("RETRACTED".into());
        d.eject_seats = None;
        d.ship_alias = None;
        d.lights = Some(false);
        d.light_amp = Some(false);
        d.staggered_fire = Some(false);
        d.doors_locked = Some(true);
        d.doors_open = Some(false);
        d.annun = normal_lights();
        d.ifcs = [("CPLD", true), ("ESP", true), ("GSAFE", false), ("LIMIT", false), ("PROX", false)]
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect();
        d.power = SYSTEMS.iter().map(|k| (k.to_string(), true)).collect();
        d.heading = Some(47.0);
        d.speed = Some(212.0);
        d.vsi = Some(-4.0);
        d.g = Some((1.2, 3.0));
        d.boost = Some((false, Some(0.8)));
        d.h2 = Some(0.76);
        d.qt = Some(0.64);
        d.radar_alt = Some(850.0);
        d.weapons = (0..4)
            .map(|_| crate::telemetry::Weapon {
                name: "LASER REPEATER".into(),
                powered: true,
                ready: true,
                in_preset: true,
            })
            .collect();
        d.weapon_preset = Some("GUNS".into());
        d.gimbals_locked = Some(false);
        d.decoys = Some(12);
        d.noise = Some(6);
        d.health = Some(1.0);
        d.oxygen = Some(0.92);
        d.hull = Some(0.94);
        d.shield = Some(0.9);
        d.shield_faces = vec![1.0, 0.95, 0.9, 0.75];
        d.master_mode = Some(("SCM", true));
        d.operator_mode = None;
        d.jump = Some(crate::telemetry::Jump { state: "IDLE".into(), ..Default::default() });
        d.wp_name = None;
        d.wp_range = None;
        d.place = ["STANTON", "MICROTECH", "NEW BABBAGE"].map(String::from).to_vec();
        d.contract = Some(crate::sctelemetry::Contract {
            title: "Medical supplies for Port Tressler".into(),
            giver: "Covalex".into(),
            objective: "Deliver the packages to the station's freight elevator".into(),
            done: 2,
            total: 4,
            ends_at: Some(util::now() + 2530.0),
        });
        d.crime = Some(0);
        d.food = Some(0.71);
        d.water = Some(0.46);
        d.heart_rate = Some(74.0);
        d.body_temp = Some(36.8);
        d.radiation = Some(0.0);
        self.moving.clear();
    }

    /// Going to a planet, a third of the way there.
    fn travel(&mut self) {
        self.d.jump =
            Some(crate::telemetry::Jump { state: "TRAVELING".into(), spool: 1.0, calibration: 1.0, eta: Some(204.0) });
        self.d.wp_name = Some("CRUSADER".into());
        self.d.wp_range = Some(31.4e6);
        self.d.master_mode = Some(("NAV", true));
    }

    pub fn move_part(&mut self, part: &str, down: bool) {
        self.d.set_part(part, Some(if down { "DEPLOYING" } else { "RETRACTING" }.into()));
        self.moving.insert(part.to_string(), MOVE_S);
    }

    fn set_power(&mut self, keys: &[&str], on: bool) {
        for k in keys {
            self.d.power.insert(k.to_string(), on);
        }
    }
}

impl Telemetry for MadeUpShip {
    fn update(&mut self, dt: f64) {
        if let Some(h) = self.d.heading {
            self.d.heading = Some((h + 3.0 * dt).rem_euclid(360.0));
        }
        let parts: Vec<String> = self.moving.keys().cloned().collect();
        for part in parts {
            let left = self.moving[&part] - dt;
            if left <= 0.0 {
                self.moving.remove(&part);
                let done = if self.d.part(&part).map(|s| s == "DEPLOYING").unwrap_or(false) {
                    "DEPLOYED"
                } else {
                    "RETRACTED"
                };
                self.d.set_part(&part, Some(done.into()));
            } else {
                self.moving.insert(part, left);
            }
        }
    }
    fn data(&self) -> &ShipData {
        &self.d
    }
    /// What the game would do when this button's key is pressed.
    fn toggle(&mut self, state: &str) {
        let now = self.d.state_of(state).unwrap_or(false);
        if ["gear", "vtol", "transform"].contains(&state) {
            self.move_part(state, !now);
        } else if let Some(keys) = power_of(state) {
            self.set_power(keys, !now);
        } else if state == "flight_ready" {
            self.set_power(&SYSTEMS, true);
        } else if state == "power_all" {
            self.set_power(&SYSTEMS, !now);
        } else if SWITCHES.contains(&state) {
            let v = self.d.switch(state).unwrap_or(false);
            self.d.set_switch(state, Some(!v));
        }
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// What a step of a situation does as it starts.
#[derive(Clone)]
enum Do {
    Tap(String),
    Press(String),
    Release(String),
    Move(&'static str, bool),
    Landed,
    SitDown,
    LeaveShip,
    HitLight(bool),
    Missile,
    Warnings,
    PoweredDown,
    Nav,
    Quantum,
    OnFoot,
    Hangar,
    Inactive,
    Stand,
    Sit,
    ShipPower(bool),
    Dead,
    Respawn,
    Startup,
    Power(bool),
    PowerDown,
    RestartWatch,
    ThrustersOff,
    SwitchOff(String),
}

type Step = (f64, String, Option<Do>);

fn still(text: &str, change: Option<Do>) -> Vec<Step> {
    vec![(f64::INFINITY, text.to_string(), change)]
}

fn st(secs: f64, text: &str, change: Option<Do>) -> Step {
    (secs, text.to_string(), change)
}

fn number(v: &Json, default: f64, lo: f64, hi: f64) -> f64 {
    match v {
        Json::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| x.clamp(lo, hi)).unwrap_or(default),
        _ => default,
    }
}

fn b64_png(s: &Surface) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.png())
}

fn zone() -> GameLogState {
    GameLogState {
        jurisdiction: Some("UEE".into()),
        armistice: Some(false),
        monitored: Some(true),
        region: Some("US EAST".into()),
        joined_at: Some(util::now() - 5000.0),
        quit: false,
        ..Default::default()
    }
}

#[derive(Clone)]
struct FakeHangar {
    online: bool,
    minutes: f64,
    lights: Vec<&'static str>,
}

impl FakeHangar {
    fn usual() -> Self {
        FakeHangar { online: false, minutes: 47.5, lights: vec!["green", "green", "red", "red", "red"] }
    }
    fn state(&self) -> HState {
        let left = self.minutes * 60.0;
        HState { online: self.online, remaining_s: left, lights: self.lights.clone(), next_change: util::now() + left }
    }
}

pub struct Preview {
    pub app: App,
    pub defaults: Json,
    hangar: FakeHangar,
    pub panel: Json,
    pub situation: String,
    pub demo: Option<String>,
    steps: Vec<Step>,
    step_no: usize,
    step_left: f64,
    text: String,
    /// button held down -> for how long
    down: BTreeMap<String, f64>,
    /// was the last press yours, or part of what's playing?
    yours: bool,
    /// newest first
    sent: VecDeque<Json>,
    sent_count: u64,
    pub frame: Vec<u8>,
    pub frame_no: u64,
    /// panels that buttons opened while it was your press: the editor opens them
    pub opened: Vec<String>,
    /// your panels' names, from the editor
    pub names: BTreeMap<String, String>,
}

impl Preview {
    /// panel_id: which of your panels this is, for buttons that open one.
    pub fn new(panel: &Json, cfg: Option<&Json>, state: &Json, panel_id: Option<String>) -> Preview {
        let mut cfg = cfg.cloned().unwrap_or_else(|| config::with_defaults(&json!({})));
        cfg["gamelog"]["enabled"] = json!(false);
        cfg["telemetry"]["enabled"] = json!(false);
        panel::apply(panel, &mut cfg);
        let args = Args { snapshot: Some("editor".into()), editor: true, ..Default::default() };
        let mut app = App::new(args, cfg, Some(Box::new(Recorder::default())), None);
        app.start();
        let c = &mut app.c;
        c.show_hidden_area = false;
        c.tel = Box::new(MadeUpShip::new());
        c.zone = Some(zone());
        c.active_override = Some("starcitizen.exe".into());
        c.stopwatch = Stopwatch::new(83.0);
        c.preview_opens = Some(Vec::new());
        let defaults = json!({"glow": number(&state["glow"], 1.0, 0.0, GLOW_MAX), "brightness": number(&state["brt"], 1.0, 0.05, 1.0)});
        c.glow = defaults["glow"].as_f64().unwrap();
        c.brt = defaults["brightness"].as_f64().unwrap();
        c.hangar_fake = Some(FakeHangar::usual().state());
        app.goto(PageId::Ship, false);
        app.c.panel_id = panel_id;
        let mut p = Preview {
            app,
            defaults,
            hangar: FakeHangar::usual(),
            panel: panel.clone(),
            situation: "flying".into(),
            demo: None,
            steps: Vec::new(),
            step_no: 0,
            step_left: 0.0,
            text: String::new(),
            down: BTreeMap::new(),
            yours: false,
            sent: VecDeque::new(),
            sent_count: 0,
            frame: Vec::new(),
            frame_no: 0,
            opened: Vec::new(),
            names: BTreeMap::new(),
        };
        p.show("flying");
        p
    }

    fn ship(&mut self) -> &mut MadeUpShip {
        self.app.c.tel.as_any().downcast_mut::<MadeUpShip>().expect("the preview's ship")
    }

    fn set_hangar(&mut self, h: FakeHangar) {
        self.app.c.hangar_fake = Some(h.state());
        self.hangar = h;
    }

    // ---- changes from the editor ----

    /// Show a changed panel straight away. Whatever's playing carries on.
    pub fn set_panel(&mut self, panel: &Json) {
        self.panel = panel.clone();
        self.app.use_panel(panel);
        if let Some(d) = &self.demo {
            if self.panel["buttons"].get(d).is_none() {
                self.show("flying");
            }
        } else if !self.can_show(&self.situation.clone()) {
            self.show("flying");
        }
    }

    /// Show a different panel, exactly as the MFD would: nothing carries over, and its buttons do nothing for a moment.
    /// The made-up ship stays as it is, unless something was playing.
    pub fn switch_panel(&mut self, panel_id: &str, panel: &Json, popup: &str) {
        self.let_go();
        self.app.pages.ship.forget(&mut self.app.c);
        self.app.c.keys.clear_events();
        let c = &mut self.app.c;
        c.osb_flash = (0, -1.0);
        c.inner_flash = (0, -1.0);
        c.panel_guard = c.t + PANEL_GUARD_S;
        c.panel_id = Some(panel_id.to_string());
        let playing = self.demo.is_some() || self.steps.len() > 1;
        if self.demo.is_some() {
            self.situation = "flying".into();
        }
        self.set_panel(panel);
        if playing {
            let s = self.situation.clone();
            self.show(&s);
        }
        self.app.c.popup = None;
        if !popup.is_empty() {
            self.app.c.popup_text(popup, 1.5);
        }
    }

    pub fn view(&mut self, glow: &Json, brightness: &Json) {
        let c = &mut self.app.c;
        c.glow = number(glow, c.glow, 0.0, GLOW_MAX);
        c.brt = number(brightness, c.brt, 0.05, 1.0);
    }

    /// The first button for a situation, or None.
    fn find(&self, kind: &str) -> Option<String> {
        let buttons = self.panel["buttons"].as_object()?;
        for (key, b) in buttons {
            let state = b["state"].as_str().unwrap_or("");
            let has_keys = util::truthy(&b["keys"]);
            let found = match kind {
                "gear" | "vtol" => state == kind,
                "off" => b["confirm"] == json!("off") && power_of(state).is_some() && has_keys,
                "always" => b["confirm"] == json!(true) && has_keys,
                "menu" => b["choices"].as_array().map(|c| !c.is_empty() && c.iter().all(util::truthy)).unwrap_or(false),
                _ => false,
            };
            if found {
                return Some(key.clone());
            }
        }
        None
    }

    pub fn can_show(&self, name: &str) -> bool {
        SITUATIONS.iter().find(|s| s.0 == name).map(|s| s.2.is_empty() || self.find(s.2).is_some()).unwrap_or(false)
    }

    // ---- buttons ----

    fn action(key: &str) -> String {
        match key.strip_prefix('i') {
            Some(n) => format!("inner{n}"),
            None => format!("osb{key}"),
        }
    }

    /// Press or release a button, exactly as the MFD would. Nothing is sent. Only your presses are listed.
    pub fn press(&mut self, key: &str, down: bool, yours: bool) {
        if key == "18" {
            let misl = app::misl_button(&self.app.c, &self.app.pages.ship);
            if !misl && !self.down.contains_key(key) {
                return; // MENU would leave the panel. During a missile warning it's MISL CLR, which works here
            }
        } else if button_id(key).is_none() {
            return;
        }
        let act = Self::action(key);
        if down {
            if self.down.contains_key(key) {
                return;
            }
            self.down.insert(key.to_string(), 0.0);
            self.yours = yours;
            self.app.c.held.insert(act.clone());
            self.app.do_action(&act, true, false);
            self.collect(Some(key));
        } else if self.down.remove(key).is_some() {
            self.app.c.held.remove(&act);
            self.app.do_action(&act, false, false);
            self.app.pages.ship.update(&mut self.app.c, 0.0); // notices straight away that it was let go
            self.collect(Some(key));
        }
        self.handle_opens();
    }

    fn tap(&mut self, key: &str) {
        self.press(key, true, false);
        self.press(key, false, false);
    }

    pub fn let_go(&mut self) {
        let keys: Vec<String> = self.down.keys().cloned().collect();
        for k in keys {
            self.press(&k, false, false);
        }
    }

    /// A button that opens a panel. In "Show it", it only says which one.
    fn handle_opens(&mut self) {
        let opens = std::mem::take(self.app.c.preview_opens.get_or_insert_with(Vec::new));
        for pid in opens {
            match self.name_of(&pid) {
                None => self.app.c.popup_text(if pid.is_empty() { "NO PANEL CHOSEN" } else { "PANEL NOT FOUND" }, 1.5),
                Some(_) if self.yours => self.opened.push(pid),
                Some(name) => self.app.c.popup_text(&name, 1.5),
            }
        }
    }

    fn name_of(&self, pid: &str) -> Option<String> {
        self.names.get(pid).cloned()
    }

    /// Write down what would have been sent, and let the made-up ship react.
    fn collect(&mut self, key: Option<&str>) {
        let events = self.app.c.keys.take_events();
        for (what, parsed) in events {
            let b = key.and_then(|k| self.panel["buttons"].get(k)).cloned().unwrap_or(json!({}));
            if self.yours {
                let k = key.unwrap_or("");
                let name = if b.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                    panel::title(k, &b)
                } else {
                    String::new()
                };
                self.sent
                    .push_front(json!({"what": what, "keys": panel::pretty_sent(&parsed), "button": k, "name": name}));
                self.sent.truncate(30);
                self.sent_count += 1;
            }
            if what == "sends" {
                if let Some(state) = b["state"].as_str().filter(|s| !s.is_empty()) {
                    self.app.c.tel.toggle(state);
                }
            }
        }
    }

    // ---- situations ----

    fn base(&mut self) {
        self.let_go();
        let c = &mut self.app.c;
        c.crt.stop();
        c.crt_off.stop();
        c.crt_down.stop();
        c.power.set(true, util::mono()); // (the last situation may have been the MFD turning off)
        self.ship().reset();
        self.app.c.active_override = Some("starcitizen.exe".into());
        self.app.c.zone = Some(zone());
        self.set_hangar(FakeHangar::usual());
        if self.app.c.page != PageId::Ship {
            self.app.goto(PageId::Ship, false);
        }
        let app = &mut self.app;
        app.pages.ship.on_leave(&mut app.c); // clears prompts, menus and held buttons
        app.pages.ship.switched_on.clear();
        app.pages.ship.note = (String::new(), "fg".into(), -1.0);
        let c = &mut app.c;
        c.popup = None;
        c.hit_until = -1.0;
        c.misl_ignored = false;
        c.misl_preview_until = -1.0;
        c.hit_at = -99.0;
        c.hit_test_until = -1.0;
        c.hit_lit = false;
        c.signal_lost_until = -1.0; // an eject never carries into another situation
        c.eject_watch = None;
        effects::reset(c); // ...and nor does any other effect
        c.situation.reset();
        c.story.reset();
        c.osb_flash = (0, -1.0);
        c.inner_flash = (0, -1.0);
        app.pages.ship.fg_ok = true;
        app.pages.ship.next_fg = -1.0;
        app.c.keys.clear_events();
    }

    /// Show a situation. The ones with more than one step repeat until you choose another.
    pub fn show(&mut self, name: &str) -> bool {
        if !self.can_show(name) {
            return false;
        }
        self.situation = name.to_string();
        self.demo = None;
        self.base();
        let steps = self.steps_for(name);
        self.start(steps);
        true
    }

    /// Show what one button does.
    pub fn show_button(&mut self, key: &str) -> bool {
        let Some(b) = self.panel["buttons"].get(key).cloned() else { return false };
        self.demo = Some(key.to_string());
        self.base();
        let steps = self.steps_button(key, &b);
        self.start(steps);
        true
    }

    fn start(&mut self, steps: Vec<Step>) {
        self.steps = steps;
        self.step_no = usize::MAX;
        self.next_step();
    }

    fn next_step(&mut self) {
        self.step_no = self.step_no.wrapping_add(1) % self.steps.len();
        let (left, text, change) = self.steps[self.step_no].clone();
        self.step_left = left;
        self.text = text;
        if let Some(d) = change {
            self.run(d);
        }
    }

    fn run(&mut self, d: Do) {
        match d {
            Do::Tap(k) => self.tap(&k),
            Do::Press(k) => self.press(&k, true, false),
            Do::Release(k) => self.press(&k, false, false),
            Do::Move(part, down) => self.ship().move_part(part, down),
            Do::Landed => {
                let s = &mut self.ship().d;
                s.landed = Some(true);
                (s.radar_alt, s.speed, s.vsi) = (Some(0.0), Some(0.0), Some(0.0));
                s.breathable = Some(true);
                s.ext_temp = Some(21.0);
                s.gear = Some("DEPLOYED".into());
                if let Some(z) = &mut self.app.c.zone {
                    z.jurisdiction = Some("CRUSADER INDUSTRIES".into());
                    z.armistice = Some(true);
                }
            }
            Do::SitDown => {
                self.ship().reset();
                self.app.c.signal_lost_until = -1.0;
                self.app.c.eject_watch = None;
            }
            Do::LeaveShip => {
                let s = &mut self.ship().d;
                s.ship = None;
                s.locomotion = Some("EVA".into());
                s.on_foot = Some(true);
            }
            Do::HitLight(on) => {
                let mut a = normal_lights();
                if on {
                    a.insert("HIT".into(), "MAJOR_FLASHING".into());
                }
                self.ship().d.annun = a;
            }
            Do::Missile => {
                let mut a = normal_lights();
                a.insert("MISL".into(), "MAJOR_FLASHING".into());
                self.ship().d.annun = a;
            }
            Do::Warnings => {
                let s = self.ship();
                let mut a = normal_lights();
                a.insert("WPN".into(), "MINOR_ON".into());
                a.insert("COOL".into(), "MAJOR_FLASHING".into());
                s.d.annun = a;
                s.set_power(&["SHLD", "EMIT", "RADR"], false);
                s.d.ifcs.insert("CPLD".into(), false);
                s.d.ifcs.insert("LIMIT".into(), true);
                s.d.hull = Some(0.38);
                s.d.shield = Some(0.0);
                s.d.shield_faces = vec![0.0; 4];
            }
            Do::PoweredDown => self.ship().set_power(&SYSTEMS, false),
            Do::Nav => {
                let s = self.ship();
                s.d.set_switch("nav_mode", Some(true));
                s.d.shield = Some(0.0);
                s.d.shield_faces = vec![0.0; 4];
                s.set_power(&["SHLD", "EMIT"], false);
            }
            Do::Quantum => {
                let s = self.ship();
                s.d.quantum = true;
                s.travel();
                s.d.gear = Some("RETRACTING".into());
                let mut a = normal_lights();
                a.insert("THR".into(), "MAJOR_ON".into());
                s.d.annun = a;
                s.d.ifcs.insert("ESP".into(), false);
                s.d.ifcs.insert("LIMIT".into(), true);
            }
            Do::OnFoot => {
                let s = &mut self.ship().d;
                s.ship = None;
                s.locomotion = Some("ON_FOOT".into());
                s.on_foot = Some(true);
                s.power.clear();
                s.ifcs.clear();
                s.gear = None;
                s.vtol = None;
                s.heading = None;
                s.speed = None;
                s.vsi = None;
                s.g = None;
                s.boost = None;
                s.h2 = None;
                s.hull = None;
                s.shield = None;
                s.shield_faces.clear();
                s.master_mode = None;
                s.jump = None;
                s.health = Some(0.64);
                s.oxygen = Some(0.28);
            }
            Do::Hangar => self.set_hangar(FakeHangar {
                online: true,
                minutes: 29.9,
                lights: vec!["green", "green", "empty", "empty", "empty"],
            }),
            Do::Inactive => self.app.c.active_override = Some("notepad.exe".into()),
            Do::Stand => {
                let s = &mut self.ship().d;
                s.ship = None;
                s.locomotion = Some("ON_FOOT".into());
                s.on_foot = Some(true);
                s.crew_role = None;
            }
            Do::Sit => {
                let s = &mut self.ship().d;
                s.ship = Some("RSI ZEUS CL".into());
                s.locomotion = Some("SEATED".into());
                s.on_foot = Some(false);
                s.crew_role = Some("PILOT".into());
            }
            Do::ShipPower(on) => self.ship().set_power(&SYSTEMS, on),
            Do::Dead => effects::event(&mut self.app.c, "ACTOR_DEAD", "the preview"),
            Do::Respawn => effects::event(&mut self.app.c, "ACTOR_RESPAWN", "the preview"),
            Do::Startup => self.app.c.crt.start(0.0),
            Do::Power(on) => self.app.c.power.set(on, util::mono()),
            Do::PowerDown => self.app.c.crt_down.start(0.0),
            Do::RestartWatch => self.app.c.stopwatch.reset(),
            Do::ThrustersOff => self.ship().set_power(&["THR"], false),
            Do::SwitchOff(state) => {
                if SWITCHES.contains(&state.as_str()) {
                    self.ship().d.set_switch(&state, Some(false));
                }
            }
        }
    }

    fn moving(part: &'static str, name: &str, up: &str, down: &str) -> Vec<Step> {
        vec![
            st(1.4, &format!("{name}: {up}"), None),
            st(MOVE_S, &format!("{name}: moving, so it blinks"), Some(Do::Move(part, true))),
            st(2.0, &format!("{name}: {down}, so it's lit"), None),
            st(MOVE_S, &format!("{name}: moving, so it blinks"), Some(Do::Move(part, false))),
        ]
    }

    fn steps_for(&mut self, name: &str) -> Vec<Step> {
        let tap = |k: &Option<String>| Some(Do::Tap(k.clone().unwrap_or_default()));
        match name {
            "gear" => Self::moving("gear", "Gear", "up", "down"),
            "vtol" => Self::moving("vtol", "VTOL", "off", "on"),
            "landed" => still("", Some(Do::Landed)),
            "second_press" => {
                let k = self.find("off");
                vec![
                    st(1.0, "On", None),
                    st(2.2, "One press: it waits for another", tap(&k)),
                    st(1.6, "No second press, so nothing is sent", None),
                    st(0.8, "One press...", tap(&k)),
                    st(2.0, "...and a second turns it off", tap(&k)),
                    st(2.4, "One press turns it back on", tap(&k)),
                ]
            }
            "eject" => {
                let k = self.find("always");
                vec![
                    st(1.0, "Ready", Some(Do::SitDown)),
                    st(2.2, "One press: a big warning, and it waits", tap(&k)),
                    st(2.0, "No second press, so nothing is sent", None),
                    st(0.8, "One press...", tap(&k)),
                    st(1.2, "...and a second sends it", tap(&k)),
                    st(
                        SIGNAL_LOST_S + 0.7,
                        "The game says you've left the ship: SIGNAL LOST, unless it's off in Settings",
                        Some(Do::LeaveShip),
                    ),
                ]
            }
            "turrets" => {
                let k = self.find("menu");
                let count = k
                    .as_ref()
                    .and_then(|k| self.panel["buttons"][k]["choices"].as_array().map(|a| a.len()))
                    .unwrap_or(0);
                let mut steps = vec![st(1.2, "Ready", None), st(0.7, "First press: the menu opens on 1", tap(&k))];
                for n in 2..=count {
                    steps.push(st(0.7, &format!("Next press: {n}"), tap(&k)));
                }
                steps.push(st(
                    self.app.pages.ship.choose_s + 0.1,
                    "Another press goes back to 1. Now it waits...",
                    tap(&k),
                ));
                steps.push(st(2.0, "...and only that one is sent", None));
                steps
            }
            "hit" => {
                if self.app.c.alert_styles.hit == "blink" {
                    vec![
                        st(2.5, "HIT light on", Some(Do::HitLight(true))),
                        st(
                            HIT_HOLD_S,
                            &format!("HIT light off: the border stays for {HIT_HOLD_S} seconds"),
                            Some(Do::HitLight(false)),
                        ),
                        st(1.2, "Over", None),
                    ]
                } else {
                    vec![
                        st(
                            3.0,
                            "HIT light on: it flashes again for as long as the light stays on",
                            Some(Do::HitLight(true)),
                        ),
                        st(1.5, "HIT light off", Some(Do::HitLight(false))),
                    ]
                }
            }
            "missile" => still("Try MISL CLR: it's on MENU's button until the warning is cleared", Some(Do::Missile)),
            "warnings" => still("", Some(Do::Warnings)),
            "powered_down" => still("", Some(Do::PoweredDown)),
            "nav" => still("The game turns the shields off, so there's no SHLD OFF warning", Some(Do::Nav)),
            "quantum" => still("GEAR doesn't blink, and there are no thruster warnings", Some(Do::Quantum)),
            "on_foot" => still("Ship buttons are dimmed", Some(Do::OnFoot)),
            "hangar" => still("The timer turns amber for the last 30 minutes", Some(Do::Hangar)),
            "inactive" => still("Buttons never send keys to other programs, and they dim", Some(Do::Inactive)),
            "seat" => {
                let lasts = effects::link_banner_s(&effects::link_style(&self.app.c)) + 0.8;
                vec![
                    st(1.4, "On foot", Some(Do::Stand)),
                    st(
                        lasts,
                        "You sit down: DATA LINK, and the buttons come in. Unless it's off in Settings",
                        Some(Do::Sit),
                    ),
                    st(2.0, "You get up: the buttons flicker as the link drops", Some(Do::Stand)),
                ]
            }
            "ship_power" => vec![
                st(1.0, "Ready", Some(Do::ShipPower(true))),
                st(
                    2.4,
                    "The ship's power goes off: the picture collapses. Unless it's off in Settings",
                    Some(Do::ShipPower(false)),
                ),
                st(2.6, "Back on: it warms up", Some(Do::ShipPower(true))),
            ],
            "death" => vec![
                st(1.0, "Flying", None),
                st(
                    DEAD_STATIC_S + 1.8,
                    "You die: static, then dim until you respawn. Unless it's off in Settings",
                    Some(Do::Dead),
                ),
                st(2.6, "You respawn: it warms up", Some(Do::Respawn)),
            ],
            "startup" => vec![st(4.0, "It plays when the MFD turns on, and at Star Citizen's menu", Some(Do::Startup))],
            "closing" => {
                if !self.app.c.power.down_on_close {
                    vec![
                        st(1.5, "Still running", Some(Do::Power(true))),
                        st(2.5, "Closed: the MFD stays on for the minutes chosen in Settings...", None),
                        st(2.0, "...then it turns off", Some(Do::Power(false))),
                    ]
                } else {
                    vec![
                        st(1.5, "Still running", Some(Do::Power(true))),
                        st(
                            POWER_DOWN_S,
                            "Closed: the picture collapses. Unless it's off in Settings",
                            Some(Do::PowerDown),
                        ),
                        st(
                            2.0,
                            "Then the MFD is off, until you press one of its buttons or the game starts again",
                            Some(Do::Power(false)),
                        ),
                    ]
                }
            }
            _ => still("", None),
        }
    }

    /// Show HIT and missile alerts in these styles from now on. Anything that isn't a style is left as it was.
    pub fn use_alerts(&mut self, styles: &Json) {
        for kind in ["hit", "missile"] {
            if let Some(v) = styles[kind].as_str().filter(|v| alerts::is_style(kind, v)) {
                if kind == "hit" {
                    self.app.c.alert_styles.hit = v.to_string();
                } else {
                    self.app.c.alert_styles.missile = v.to_string();
                }
            }
        }
    }

    /// Show sitting down in this style from now on. Anything that isn't a style is left as it was.
    pub fn use_link(&mut self, style: &Json) {
        if let Some(s) = style.as_str().filter(|s| effects::LINK_STYLES.iter().any(|(k, _)| k == s)) {
            if !self.app.c.cfg["effects"].is_object() {
                self.app.c.cfg["effects"] = json!({});
            }
            self.app.c.cfg["effects"]["link_style"] = json!(s);
        }
    }

    /// Show Star Citizen closing as the Settings tab's choice has it from now on.
    pub fn use_power_down(&mut self, on: &Json) {
        if let Some(b) = on.as_bool() {
            self.app.c.power.down_on_close = b;
        }
    }

    /// What this button does, based on its type and status light.
    fn steps_button(&mut self, key: &str, b: &Json) -> Vec<Step> {
        let k = key.to_string();
        let tap = || Some(Do::Tap(k.clone()));
        let state = b["state"].as_str().unwrap_or("").to_string();
        let missing = panel::combos(b).iter().any(|c| c.is_empty());
        if b["action"] == json!("stopwatch") {
            return vec![
                st(0.6, "Ready", Some(Do::RestartWatch)),
                st(3.2, "A press starts it", tap()),
                st(2.0, "Another press stops it", tap()),
                st(2.0, "Keep it down for a second to reset it", Some(Do::Press(k.clone()))),
                st(1.0, "Reset", Some(Do::Release(k.clone()))),
            ];
        }
        if let Some(open) = b.get("open") {
            let open = open.as_str().unwrap_or("");
            let name = self.name_of(open);
            let text = match name {
                Some(n) => format!("Pressed: it opens {n}"),
                None if open.is_empty() => "It doesn't have a panel to open yet".into(),
                None => "Its panel has been deleted".into(),
            };
            return vec![st(0.8, "Ready", None), st(2.2, &text, tap())];
        }
        if util::truthy(&b["in_game"]) {
            return vec![st(1.5, "The game reads this button itself", tap()), st(1.0, "", None)];
        }
        if missing {
            return vec![st(2.0, "It has no key yet, so nothing is sent", tap()), st(1.0, "", None)];
        }
        if let Some(choices) = b.get("choices").and_then(|c| c.as_array()) {
            let mut steps = vec![st(1.0, "Ready", None), st(0.7, "First press: the menu opens on 1", tap())];
            for n in 2..=choices.len() {
                steps.push(st(0.7, &format!("Next press: {n}"), tap()));
            }
            steps.push(st(self.app.pages.ship.choose_s + 1.5, "When the bar runs out, that one is sent", None));
            return steps;
        }
        let moves = ["gear", "vtol", "transform"].contains(&state.as_str());
        if util::truthy(&b["hold"]) && util::truthy(&b["hold_alone"]) {
            let text = format!(
                "A tap sends its keys when you let go{}",
                if moves { ": it blinks while it moves" } else { "" }
            );
            return vec![
                st(1.0, "Ready", None),
                st(if moves { MOVE_S } else { 1.6 }, &text, tap()),
                st(2.2, "Kept down, its keys are held instead, with no tap first", Some(Do::Press(k.clone()))),
                st(1.2, "Let go", Some(Do::Release(k.clone()))),
            ];
        }
        if util::truthy(&b["hold"]) {
            return vec![
                st(0.8, "Ready", None),
                st(1.6, "A tap sends its keys once", tap()),
                st(2.0, "Keep it down, and its keys are held down too", Some(Do::Press(k.clone()))),
                st(1.2, "Let go", Some(Do::Release(k.clone()))),
            ];
        }
        if b["confirm"] == json!(true) {
            return vec![
                st(1.0, "Ready", None),
                st(1.0, "One press: it waits for another", tap()),
                st(2.5, "The second press sends its keys", tap()),
            ];
        }
        if b["confirm"] == json!("off") && power_of(&state).is_some() {
            return vec![
                st(1.0, "On", None),
                st(1.0, "To turn it off, one press...", tap()),
                st(2.4, "...then a second", tap()),
                st(2.4, "To turn it on, just one press", tap()),
            ];
        }
        if b["confirm"] == json!("off") {
            return vec![
                st(1.0, "Ready", None),
                st(1.0, "One press: it waits for another", tap()),
                st(2.4, "The second press sends its keys", tap()),
            ];
        }
        if moves {
            let (down, up) = match state.as_str() {
                "gear" => ("down", "up"),
                "vtol" => ("on", "off"),
                _ => ("deployed", "retracted"),
            };
            return vec![
                st(1.2, &util::title_case(up), None),
                st(MOVE_S, "Pressed: it blinks while it moves", tap()),
                st(1.8, &format!("{}, so it's lit", util::title_case(down)), None),
                st(MOVE_S, "Pressed again: it blinks while it moves", tap()),
            ];
        }
        if state == "flight_ready" {
            return vec![
                st(1.2, "Thrusters off", Some(Do::ThrustersOff)),
                st(2.4, "Pressed: everything is on, so it's lit", tap()),
            ];
        }
        if state == "power_all" || power_of(&state).is_some() {
            return vec![
                st(1.4, "On, so it's lit", None),
                st(2.0, "Pressed: off", tap()),
                st(2.0, "Pressed: on again", tap()),
            ];
        }
        if !state.is_empty() {
            return vec![
                st(1.2, "Off", Some(Do::SwitchOff(state.clone()))),
                st(2.0, "Pressed: on, so it's lit", tap()),
                st(1.6, "Pressed: off again", tap()),
            ];
        }
        vec![st(0.8, "Ready", None), st(2.2, "Pressed: its keys are sent", tap())]
    }

    // ---- frames ----

    /// Move on by dt seconds and draw. True if there's something new to show.
    pub fn tick(&mut self, dt: f64) -> bool {
        let mut left = dt.clamp(0.0, 0.25);
        while left > 1e-9 {
            let part = left.min(0.05);
            left -= part;
            if self.step_left.is_finite() {
                self.step_left -= part;
                if self.step_left <= 0.0 {
                    self.next_step();
                }
            }
            let keys: Vec<String> = self.down.keys().cloned().collect();
            for k in keys {
                let t = self.down[&k] + part;
                self.down.insert(k.clone(), t);
                if t > MAX_DOWN_S {
                    self.press(&k, false, false);
                }
            }
            let page = &self.app.pages.ship;
            let source =
                page.choosing.as_ref().map(|c| c.0.clone()).or_else(|| page.hold.as_ref().map(|h| h.0.clone()));
            self.app.update(part);
            self.collect(source.as_deref());
            self.handle_opens();
        }
        self.draw()
    }

    pub fn draw(&mut self) -> bool {
        self.app.render();
        let image = self.app.panel.sub(self.area()).rgba();
        if image == self.frame {
            return false;
        }
        self.frame = image;
        self.frame_no += 1;
        true
    }

    pub fn area(&self) -> Rect {
        let (x, y, size) = self.app.c.viewport();
        Rect::new(x, y, size, size)
    }

    pub fn status(&self) -> Json {
        json!({"situation": self.situation, "demo": self.demo, "text": self.text, "sent": self.sent.iter().collect::<Vec<_>>(),
               "sent_count": self.sent_count, "down": self.down.keys().collect::<Vec<_>>(), "playing": self.steps.len() > 1,
               "glow": self.app.c.glow, "brightness": self.app.c.brt})
    }

    // ---- where things are ----

    /// Where each physical button is, as fractions of the visible square: key -> [x, y, side].
    pub fn places(&self) -> Json {
        let lay = self.app.c.osb_layout();
        let mut out = serde_json::Map::new();
        for n in 1..=20 {
            let (x, y, side) = osb_edge_point(n, 1.0, &lay);
            out.insert(n.to_string(), json!([x, y, side.to_string()]));
        }
        for i in 1..=16 {
            let (x, y, side) = inner_edge_point(i, 1.0, &lay);
            out.insert(format!("i{i}"), json!([x, y, side.to_string()]));
        }
        Json::Object(out)
    }

    /// Each label's box, as fractions of the visible square [x, y, width, height], and any that don't fit.
    pub fn labels(&self) -> (Json, Vec<Json>) {
        let c = &self.app.c;
        let p = &c.paint;
        let page = &self.app.pages.ship;
        let s = c.viewport().2;
        let sf = s as f64;
        p.scale.set(sf / 768.0);
        if let Some(view) = page.view {
            return self.tiles(view);
        }
        let lay = c.osb_layout();
        let inset = util::f(&c.cfg, &["osb", "inset"], 0.0) * sf / 768.0;
        let size = util::f(&c.cfg, &["osb", "font_size"], 22.0);
        let slider = page.slider_parts(c, sf);
        let mut list: Vec<(String, String)> = self.panel["buttons"]
            .as_object()
            .map(|m| m.iter().map(|(k, b)| (k.clone(), b["label"].as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default();
        list.push(("18".into(), "MENU".into()));
        let size_of = |key: &str, text: &str| p.label_size(text, size, &page.symbol_style(c, key));
        let mut rects: Vec<(String, Rect, char)> = Vec::new();
        for (key, text) in &list {
            let black = key.starts_with('i');
            let Ok(n) = (if black { &key[1..] } else { &key[..] }).parse::<u32>() else { continue };
            let (x, mut y, anchor) =
                if black { inner_anchor(n, sf, &lay, inset) } else { osb_anchor(n, sf, &lay, inset) };
            let side = if black { inner_edge_point(n, sf, &lay).2 } else { osb_edge_point(n, sf, &lay).2 };
            let (w, h) = size_of(key, text);
            let osb = |n: u32| list.iter().find(|(k, _)| *k == n.to_string()).map(|(k, t)| size_of(k, t));
            if let Some((lift, _)) = black.then(|| inner_lift(p, n, w, sf, &lay, osb)).flatten() {
                y += styles::inward(side).1 as f64 * lift;
            }
            let mut r = Rect::new(0, 0, w, h).anchored(anchor, (rnd(x), rnd(y)));
            if slider.get(key).copied() == Some("middle") {
                r.move_ip(styles::inward(side).0 * p.px(styles::SLIDER_SHIFT), 0);
            }
            rects.push((key.clone(), r.inflate(p.px(12.0), 0), side));
        }
        let mut notes = Vec::new();
        let mut names: BTreeMap<String, String> = self.panel["buttons"]
            .as_object()
            .map(|m| m.iter().map(|(k, b)| (k.clone(), panel::title(k, b))).collect())
            .unwrap_or_default();
        names.insert("18".into(), "MENU".into());
        let all: Vec<String> = names.values().cloned().collect();
        let names: BTreeMap<String, String> = names
            .into_iter()
            .map(|(k, t)| {
                let twice = all.iter().filter(|x| **x == t).count() > 1;
                let shown = if twice { format!("{t} ({})", panel::place(&k)) } else { t };
                (k, shown)
            })
            .collect();
        for (i, (a, ra, side)) in rects.iter().enumerate() {
            for (b, rb, _) in &rects[i + 1..] {
                if ra.colliderect(rb) {
                    let w = if b != "18" { b } else { a };
                    notes.push(json!({"where": format!("button {w}"), "text": format!("{} and {} overlap.", names[a], names[b])}));
                }
            }
            let reach = match side {
                'L' => ra.right(),
                'R' => s - ra.left(),
                _ => 0,
            };
            if (*side == 'L' || *side == 'R') && reach as f64 > sf * 0.19 {
                notes.push(json!({"where": format!("button {a}"), "text": format!("{} may run into the middle. Try shorter words, or two lines.", names[a])}));
            }
        }
        for (_, _, item, top, bottom) in layout::arrange_all(&self.panel["widgets"]).unwrap_or_default() {
            let width = layout::size_of(&item).1;
            let bx = Rect::new(rnd(sf * (0.5 - width / 2.0)), rnd(sf * top), rnd(sf * width), rnd(sf * (bottom - top)));
            for (key, r, side) in &rects {
                if (*side == 'T' || *side == 'B') && key != "18" && r.inflate(-p.px(12.0), -p.px(4.0)).colliderect(&bx)
                {
                    let title = layout::kind(item["type"].as_str().unwrap_or("")).map(|k| k.title).unwrap_or("");
                    notes.push(json!({"where": format!("button {key}"),
                                      "text": format!("{} runs into the {title} widget. Try fewer lines, or move the widget.", names[key])}));
                }
            }
        }
        let boxes: serde_json::Map<String, Json> = rects
            .iter()
            .map(|(k, r, _)| (k.clone(), json!([r.x as f64 / sf, r.y as f64 / sf, r.w as f64 / sf, r.h as f64 / sf])))
            .collect();
        (Json::Object(boxes), notes)
    }

    /// labels(), for a view: its buttons are tiles, all the same size, so only their words can be too long.
    fn tiles(&self, view: crate::views::View) -> (Json, Vec<Json>) {
        let c = &self.app.c;
        let mut boxes = serde_json::Map::new();
        let mut notes = Vec::new();
        for (b, r, room) in crate::views::tiles(&self.app.pages.ship, c, view) {
            let k = crate::views::SQUARE;
            boxes.insert(b.id.clone(), json!([r.0 / k, r.1 / k, r.2 / k, r.3 / k]));
            if room.is_some_and(|room| c.paint.words_width(&b.caption.replace('\n', " "), 16.5, true) > room) {
                let name = self.panel["buttons"].get(&b.id).map(|x| panel::title(&b.id, x)).unwrap_or(b.caption);
                notes.push(json!({"where": format!("button {}", b.id),
                                  "text": format!("{name}'s words are too long for its button. Try fewer letters.")}));
            }
        }
        (Json::Object(boxes), notes)
    }

    /// Each widget's box, as fractions of the visible square.
    pub fn widget_places(&self) -> Json {
        let list = layout::arrange_all(&self.panel["widgets"]).unwrap_or_default();
        list.into_iter()
            .map(|(area, i, item, top, bottom)| {
                let w = layout::size_of(&item).1;
                json!({"area": area, "index": i, "type": item["type"], "box": [0.5 - w / 2.0, top, w, bottom - top]})
            })
            .collect()
    }

    /// A small picture of every widget, drawn by the app in the panel's own colors: {type: PNG as base64}.
    pub fn widget_pictures(&mut self) -> Json {
        let s = self.app.c.viewport().2;
        let sf = s as f64;
        let glow = self.defaults["glow"].as_f64().unwrap_or(1.0);
        let mut ship = MadeUpShip::new();
        ship.d.landed = Some(true);
        ship.d.annun = [("WPN", "MINOR_ON"), ("COOL", "MAJOR_ON"), ("PWR", "NOMINAL"), ("THR", "NOMINAL")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        ship.d.power.insert("RADR".into(), false);
        ship.d.hull = Some(0.82);
        ship.d.shield = Some(0.58);
        ship.d.shield_faces = vec![0.9, 0.7, 0.25, 0.5];
        ship.travel();
        let keep_tel = std::mem::replace(&mut self.app.c.tel, Box::new(ship));
        let keep_watch = std::mem::replace(&mut self.app.c.stopwatch, Stopwatch::new(83.0));
        let keep_scale = self.app.c.paint.scale.get();
        let keep_soft = self.app.c.soft_areas.borrow().clone();
        let mut out = serde_json::Map::new();
        {
            let c = &self.app.c;
            let gl = c.gl_state();
            for kind in layout::KINDS.iter() {
                let item = layout::new(kind.name);
                let (height, width) = layout::size_of(&item);
                let mut image = Surface::new(s, s);
                c.paint.scale.set(sf / 768.0);
                c.soft_areas.borrow_mut().clear();
                widgets::draw_one(&self.app.pages.ship, c, &mut image, gl.as_ref(), &item, 0.4, 0.4 + height);
                apply_glow(&mut image, glow);
                for (r, level) in c.soft_areas.borrow().iter() {
                    let m = util::pyround(255.0 * level) as u8;
                    image.fill_blend((m, m, m), Some(*r), Blend::Mult);
                }
                let wide = width.max(0.30);
                let area = Rect::new(
                    rnd(sf * (0.5 - wide / 2.0)),
                    rnd(sf * 0.394),
                    rnd(sf * wide),
                    rnd(sf * (height + 0.012)),
                );
                out.insert(kind.name.to_string(), json!(b64_png(&image.sub(area))));
            }
        }
        self.app.c.tel = keep_tel;
        self.app.c.stopwatch = keep_watch;
        self.app.c.paint.scale.set(keep_scale);
        *self.app.c.soft_areas.borrow_mut() = keep_soft;
        Json::Object(out)
    }

    /// A small picture of every choice for one style, drawn by the app in the panel's own colors: {choice: PNG as base64}.
    pub fn pictures(&mut self, kind: &str) -> Json {
        let Some(choices) = styles::choices(kind) else { return json!({}) };
        let own: Vec<(String, crate::canvas::Rgb)> = self
            .app
            .c
            .paint
            .colors
            .iter()
            .filter(|(k, _)| k.starts_with("button "))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let c = &mut self.app.c;
        c.fx.quiet = true; // whatever's playing doesn't get into the pictures
        let keep_buttons = c.cfg["sc_keys"]["buttons"].clone();
        let keep_groups = c.cfg["ship_page"]["groups"].clone();
        let keep_view = c.cfg["ship_page"]["view"].take(); // the styles are for panels of widgets
        let keep_style = c.style.clone();
        let keep_page = c.page;
        let keep_popup = c.popup.take();
        let (keep_glow, keep_brt, keep_hit, keep_misl) = (c.glow, c.brt, c.hit_until, c.misl_alert);
        let keep_widgets = c.ship_widgets.clone();
        let keep_paused = c.ship_paused;
        c.cfg["sc_keys"]["buttons"] = json!({
            "1": {"label": "+", "keys": "f1"}, "i1": {"label": "WPN", "keys": "f1", "state": "weapons"},
            "2": {"label": "-", "keys": "f1"}, "i2": {"label": "GEAR", "keys": "f1", "state": "gear"},
            "3": {"label": "VTOL", "keys": "f1", "state": "vtol"}});
        c.cfg["ship_page"]["groups"] = json!([["1", "2"], ["i2", "3"]]);
        let mut sample = ShipPage::new(c);
        sample.fg_ok = true;
        sample.armed = (None, -9.0);
        let keep_ship_page = std::mem::replace(&mut self.app.pages.ship, sample);
        let keep_tel = std::mem::replace(&mut self.app.c.tel, Box::new(MadeUpShip::new()));
        let c = &mut self.app.c;
        c.page = PageId::Ship;
        c.hit_until = -1.0;
        c.misl_alert = false;
        c.glow = self.defaults["glow"].as_f64().unwrap_or(1.0);
        c.brt = 1.0;
        let s = c.viewport().2;
        let sf = s as f64;
        let lay = c.osb_layout();
        let (_, top, _) = osb_edge_point(1, sf, &lay);
        let (_, bottom, _) = osb_edge_point(3, sf, &lay);
        let last = if kind != "groups" { osb_edge_point(2, sf, &lay).1 } else { bottom };
        let mut area =
            Rect::new(0, rnd(top - 34.0 * sf / 768.0), rnd(124.0 * sf / 768.0), rnd(last - top + 68.0 * sf / 768.0));
        if kind == "black_marks" {
            area = Rect::new(
                0,
                rnd(top - 22.0 * sf / 768.0),
                rnd(66.0 * sf / 768.0),
                rnd(inner_edge_point(1, sf, &lay).1 - top + 44.0 * sf / 768.0),
            );
        }
        let mut out = serde_json::Map::new();
        for (choice, _) in choices.iter() {
            let mut style = keep_style.clone();
            style[kind] = json!(choice);
            if kind == "black_marks" {
                style["marks"] = json!("upright");
            }
            self.app.c.style = style;
            let mut image = self.app.draw_page(s, None).sub(area);
            if kind == "black_marks" {
                image = image.scale(image.w * 2, image.h * 2);
            }
            out.insert(choice.to_string(), json!(b64_png(&image)));
        }
        self.app.pages.ship = keep_ship_page;
        let c = &mut self.app.c;
        c.tel = keep_tel;
        c.page = keep_page;
        c.style = keep_style;
        c.popup = keep_popup;
        c.glow = keep_glow;
        c.brt = keep_brt;
        c.hit_until = keep_hit;
        c.misl_alert = keep_misl;
        c.cfg["sc_keys"]["buttons"] = keep_buttons;
        c.cfg["ship_page"]["groups"] = keep_groups;
        c.cfg["ship_page"]["view"] = keep_view;
        c.ship_widgets = keep_widgets;
        c.ship_paused = keep_paused;
        c.fx.quiet = false;
        for (k, v) in own {
            c.paint.colors.insert(k, v); // the sample page doesn't have the buttons' own colors
        }
        Json::Object(out)
    }

    pub fn close(&mut self) {
        self.let_go();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(panel: &Json) -> (Json, Vec<String>) {
        let p = Preview::new(panel, None, &json!({}), None);
        let (boxes, notes) = p.labels();
        let text = notes.iter().filter_map(|n| n["text"].as_str().map(String::from)).collect();
        (boxes, text)
    }

    /// No ready-made panel has labels on top of each other, or on its widgets.
    #[test]
    fn ready_made_labels_are_apart() {
        for (id, _, _, _) in panel::READY_MADE {
            let (_, notes) = overlaps(&panel::ready_made(id).unwrap());
            assert!(notes.is_empty(), "{id}: {notes:?}");
        }
    }

    /// A black button's label on the top or bottom row goes past its neighbours if it would touch them, and stays
    /// level with them if there's room.
    #[test]
    fn a_long_label_between_two_others_moves_in() {
        let b = |label: &str| json!({"label": label, "keys": "f9", "name": label});
        let (boxes, notes) = overlaps(&json!({"format": 1, "name": "T", "buttons": {
            "6": b("LIGHTS"), "i5": b("STAGGER"), "7": b("DOORS"), "9": b("A"), "i8": b("B"), "10": b("C"),
            "20": b("TURR\n1-3"), "i16": b("STAGGER"), "19": b("WINGS")}}));
        assert!(notes.is_empty(), "{notes:?}");
        let edge =
            |k: &str, far: bool| boxes[k][1].as_f64().unwrap() + if far { boxes[k][3].as_f64().unwrap() } else { 0.0 };
        assert!(edge("i5", false) >= edge("6", true), "above: {boxes}");
        assert!(edge("i16", true) <= edge("20", false), "below: {boxes}");
        assert_eq!(edge("i8", false), edge("9", false));
    }
}
