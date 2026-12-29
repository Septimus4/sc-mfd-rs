//! Everything the pages, widgets and effects share: settings, the ship's data, timers, popups and the hardware. The
//! App owns this and the pages; a page gets the Core to read and change, and asks the App for anything that changes
//! which page is up (Req), which runs straight after.
use crate::alerts;
use crate::book::Book;
use crate::canvas::Rect;
use crate::config;
use crate::crt::{Crt, Kind};
use crate::effects::FxState;
use crate::gamelog::{GameLog, GameLogState};
use crate::hangar::{HState, HangarStatus};
use crate::hw::InputManager;
use crate::keys::Keys;
use crate::lights::Lights;
use crate::mirror::Mirror;
use crate::power::{GameWatch, PowerRules};
use crate::release::Releases;
use crate::render::{Lay, Painter};
use crate::screen::Screen;
use crate::sctelemetry::GameTelemetry;
use crate::ships::ShipList;
use crate::situation::{Now, Situation};
use crate::sounds::ButtonSounds;
use crate::story::Story;
use crate::telemetry::{ShipData, Telemetry};
use crate::tray::Tray;
use crate::util::{self, Json};
use crate::winmon::Monitor;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Clone, Default, Debug)]
pub struct Args {
    pub window: bool,
    pub map: bool,
    pub list: bool,
    pub snapshot: Option<String>,
    pub background: bool,
    pub verbose: bool,
    pub replace: bool,
    pub editor: bool,
    pub folder: Option<String>,
    pub port: Option<u16>,
    pub no_browser: bool,
    pub start_from: Option<String>,
    /// how many MFDs to run (--mfds), when it's given
    pub mfds: Option<usize>,
    /// the editor edits this MFD's panels (--mfd, 1-based)
    pub mfd: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum PageId {
    Menu,
    Hsi,
    Sys,
    Ship,
    Test,
    Cal,
    Map,
}

impl PageId {
    pub const ALL: [PageId; 7] =
        [PageId::Menu, PageId::Hsi, PageId::Sys, PageId::Ship, PageId::Test, PageId::Cal, PageId::Map];
    pub fn name(self) -> &'static str {
        match self {
            PageId::Menu => "MENU",
            PageId::Hsi => "HSI",
            PageId::Sys => "SYS",
            PageId::Ship => "SHIP",
            PageId::Test => "TEST",
            PageId::Cal => "CAL",
            PageId::Map => "MAP",
        }
    }
    pub fn from_name(n: &str) -> Option<PageId> {
        PageId::ALL.iter().copied().find(|p| p.name() == n)
    }
}

/// What a page asks the App to do, once the page has finished.
#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Goto(PageId),
    OpenPanel(String),
    PutHere(String),
    OpenEditor,
    Quit,
    FinishMapping,
    CancelMapping,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Text(String),
    Brt,
    Lights,
    Cont,
    /// DATA LINK: (title, ship, when it started)
    Link(String, String, f64),
}

/// The stopwatch widget's time. It only runs on the MFD.
#[derive(Clone, Debug)]
pub struct Stopwatch {
    before: f64,
    since: Option<f64>,
}

impl Stopwatch {
    pub fn new(seconds: f64) -> Self {
        Stopwatch { before: seconds, since: None }
    }
    pub fn running(&self) -> bool {
        self.since.is_some()
    }
    pub fn seconds(&self) -> f64 {
        self.before + self.since.map(|s| util::mono() - s).unwrap_or(0.0)
    }
    pub fn toggle(&mut self) {
        if self.running() {
            self.before = self.seconds();
            self.since = None;
        } else {
            self.since = Some(util::mono());
        }
    }
    pub fn reset(&mut self) {
        self.before = 0.0;
        self.since = None;
    }
}

pub struct EjectWatch {
    pub at: f64,
    pub epoch: f64,
    pub ship: String,
    pub seen: (Option<String>, String),
    pub events: BTreeSet<(u64, String)>,
}

/// A label: (text, lit, color).
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub boxed: bool,
    pub color: String,
}

impl Label {
    pub fn new(text: impl Into<String>) -> Label {
        Label { text: text.into(), boxed: false, color: "fg".into() }
    }
    pub fn lit(text: impl Into<String>, boxed: bool) -> Label {
        Label { text: text.into(), boxed, color: "fg".into() }
    }
    pub fn full(text: impl Into<String>, boxed: bool, color: &str) -> Label {
        Label { text: text.into(), boxed, color: color.into() }
    }
}

pub type Labels = BTreeMap<u32, Label>;

/// A menu on the popup panel: (title, options, selected, time left 0-1).
pub type Menu = (String, Vec<String>, usize, f64);

pub struct Core {
    pub args: Args,
    /// which MFD this is, 0-based (0 is the primary one, with the tray icon)
    pub station: usize,
    /// how many MFDs there are
    pub stations: usize,
    /// this MFD's own folder: config.json, state.json and its panels
    pub folder: std::path::PathBuf,
    pub cfg: Json,
    pub profile: u8,
    pub book: Option<Book>,
    pub panel_id: Option<String>,
    pub panel_used: Option<Json>,
    pub panel_guard: f64,
    /// how many of the panel's buttons this MFD has no room for
    pub left_out: usize,
    pub style: Json,
    pub window_mode: bool,
    pub running: bool,
    pub t: f64,
    pub brt: f64,
    pub off_switch: bool,
    pub glow: f64,
    pub stopwatch: Stopwatch,
    pub hardware: bool,
    pub background: bool,
    pub power: PowerRules,
    pub lights: i64,
    /// DAY/NGT at NGT: the screen's dimmer range, and dimmer button lights
    pub night: bool,
    pub ships_seen: Vec<String>,
    pub alert_flash: i64,
    pub flash_preview_at: f64,
    pub backlight: Option<u32>,
    pub game_watch: Option<GameWatch>,
    pub mfd_screen: Option<Screen>,
    pub mfd_lights: Option<Lights>,
    pub tray: Option<Tray>,
    pub restore_on_exit: bool,
    pub light_repeat: Option<(String, i32, f64)>,
    /// until when the button lights show their level as set, not dimmed: a few seconds after it's changed, so you
    /// can see what you chose even while the game isn't in front
    pub lights_shown_until: f64,
    pub mon_missing: bool,
    pub no_screen_notice_at: Option<f64>,
    pub starts_with_windows: Arc<AtomicBool>,
    pub signal_lost_until: f64,
    pub eject_watch: Option<EjectWatch>,
    pub settings_sent: Option<Json>,
    pub settings_found: u64,
    pub settings_at: f64,
    pub settings_sent_at: f64,
    pub gamelog_problem: String,
    /// whose colors the pages are in now, while "ship_colors" is on: a name from panel::MAKERS
    pub maker_colors: Option<&'static str>,
    pub next_tray: f64,
    pub crt: Crt,
    pub crt_off: Crt,
    pub crt_down: Crt,
    pub mfd_was_on: Option<bool>,
    pub ready_session: Option<u64>,
    pub off_again: Vec<f64>,
    pub knob_last: f64,
    pub knob_dir: i32,
    pub profile_pages: BTreeMap<u8, String>,
    pub popup: Option<(Popup, f64)>,
    pub osb_flash: (u32, f64),
    pub inner_flash: (u32, f64),
    pub hit_until: f64,
    pub hit_at: f64,
    pub hit_test_until: f64,
    pub hit_lit: bool,
    pub alert_styles: alerts::Styles,
    pub misl_ignored: bool,
    pub misl_alert: bool,
    pub misl_preview_until: f64,
    pub prev_page: Option<PageId>,
    pub page: PageId,
    pub soft_areas: RefCell<Vec<(Rect, f64)>>,
    pub fx_boxes: RefCell<Vec<(Rect, f64)>>,
    pub mon: Option<Monitor>,
    pub dirty_at: Option<f64>,
    pub mirror: Option<Mirror>,
    pub mirroring: bool,
    pub next_mon_check: f64,
    pub map_autostarted: bool,
    pub game_tlm: Option<Arc<GameTelemetry>>,
    pub ship_list: Arc<ShipList>,
    pub tel: Box<dyn Telemetry>,
    pub releases: Arc<Releases>,
    pub hw: InputManager,
    pub keys: Box<dyn Keys>,
    pub held: BTreeSet<String>,
    pub sounds: ButtonSounds,
    pub sound_result: Option<&'static str>,
    pub refuel_seen: Option<f64>,
    pub hangar: Option<Arc<HangarStatus>>,
    pub gamelog: Option<Arc<GameLog>>,
    pub paint: Painter,
    pub hint_paint: Painter,
    pub fx: FxState,
    pub situation: Situation,
    /// the moment of the flight, and what has just happened
    pub story: Story,
    pub auto_live: bool,
    pub by_hand: Option<Option<Now>>,
    pub panel_size: (i32, i32),
    pub show_hidden_area: bool,
    pub req: Vec<Req>,
    // ---- the editor's preview replaces these ----
    /// Game.log as the preview makes it up
    pub zone: Option<GameLogState>,
    /// the hangar timer, as the preview makes it up
    pub hangar_fake: Option<HState>,
    /// the program in front, as the preview makes it up
    pub active_override: Option<String>,
    /// never saves settings (the editor's preview and snapshots)
    pub no_save: bool,
    /// panels opened by a button, for the preview to handle instead
    pub preview_opens: Option<Vec<String>>,
    // ---- kept up to date by the pages, for the effects ----
    pub ship_paused: bool,
    pub ship_widgets: Json,
    pub page_prompting: bool,
}

impl Core {
    pub fn tel(&self) -> &ShipData {
        self.tel.data()
    }

    pub fn popup_text(&mut self, text: &str, dur: f64) {
        self.popup = Some((Popup::Text(text.to_string()), self.t + dur));
    }

    /// Dim part of the page this frame, after the glow is added. A darker color isn't enough on its own, because the
    /// glow can bring it back to full brightness.
    pub fn soften(&self, r: Rect, level: f64) {
        self.soft_areas.borrow_mut().push((r, level));
    }

    /// (row, col) end positions of the buttons, see render.rs.
    pub fn osb_layout(&self) -> Lay {
        let get = |key: &str| -> [f64; 2] {
            let v = &self.cfg["osb"][key];
            match (v.get(0).and_then(|x| x.as_f64()), v.get(1).and_then(|x| x.as_f64())) {
                (Some(a), Some(b)) if v.as_array().map(|a| a.len()) == Some(2) => [a, b],
                _ => [0.196, 0.804],
            }
        };
        (get("row"), get("col"))
    }

    /// The visible square (x, y, size) inside the panel.
    pub fn viewport(&self) -> (i32, i32, i32) {
        let (pw, ph) = self.panel_size;
        let vp = &self.cfg["display"]["viewport"];
        if let Some(a) = vp.as_array().filter(|a| a.len() == 3) {
            let n = |i: usize| a[i].as_f64().map(|v| v as i32).unwrap_or(0);
            let s = n(2).min(pw).min(ph).max(200);
            return (n(0).min(pw - s).max(0), n(1).min(ph - s).max(0), s);
        }
        let s = pw.min(ph);
        ((pw - s) / 2, ph - s, s) // the bezel hides the top of the panel
    }

    pub fn profile_cfg(&self, n: u8) -> Json {
        self.cfg["profiles"]
            .get(n.to_string())
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"name": format!("P{n}"), "home": "MENU"}))
    }

    /// The corner clock: "12h" or "24h". It's this PC's own time.
    pub fn clock_style(&self) -> &'static str {
        if self.cfg["display"]["clock"].as_str() == Some("24h") {
            "24h"
        } else {
            "12h"
        }
    }

    /// A HIT or missile alert is up. Nothing is white then, so nothing competes with it.
    pub fn alerting(&self) -> bool {
        self.t < self.hit_until || self.misl_alert
    }

    pub fn popup_showing(&self) -> bool {
        matches!(&self.popup, Some((_, until)) if self.t < *until) && !self.page_prompting
    }

    /// Game.log's state, or None if it isn't being read.
    pub fn gl_state(&self) -> Option<GameLogState> {
        if let Some(z) = &self.zone {
            return Some(z.clone());
        }
        self.gamelog.as_ref().map(|g| g.state())
    }

    pub fn gamelog_path(&self) -> Option<String> {
        if self.zone.is_some() {
            return Some("Game.log".into());
        }
        self.gamelog.as_ref().and_then(|g| g.path())
    }

    pub fn gamelog_running(&self) -> bool {
        if self.zone.is_some() {
            return true;
        }
        self.gamelog.as_ref().map(|g| g.is_running()).unwrap_or(false)
    }

    /// The program whose window is in front, as a lower-case file name.
    pub fn foreground_exe(&self) -> String {
        match &self.active_override {
            Some(a) => a.clone(),
            None => crate::keys::foreground_exe(),
        }
    }

    pub fn save_config(&self) -> bool {
        if self.no_save {
            return true;
        }
        config::save_config_in(&self.folder, &self.cfg)
    }

    /// True for the first MFD, which also owns the tray icon, Show on MFD and the checks that are done once.
    pub fn primary(&self) -> bool {
        self.station == 0
    }

    pub fn mark_dirty(&mut self) {
        self.dirty_at = Some(self.t);
    }

    pub fn game_status(&self) -> String {
        self.game_tlm.as_ref().map(|g| g.status()).unwrap_or_else(|| "OFF".into())
    }

    pub fn book_panel_name(&self, id: &str) -> String {
        self.book.as_ref().map(|b| b.name(id)).unwrap_or_default()
    }

    /// A test of an alert, without being shot at: TEST's buttons, and the Settings tab's.
    pub fn preview_alert(&mut self, kind: &str) {
        if kind == "hit" {
            self.misl_preview_until = -1.0; // a missile warning always wins, so a test of one ends first
            if self.alert_styles.hit == "blink" {
                self.hit_until = self.t + crate::app::HIT_HOLD_S;
            } else {
                self.hit_test_until = self.t + crate::app::HIT_TEST_S;
                self.hit_lit = true;
                self.hit_pulse();
            }
        } else {
            self.misl_preview_until = self.t + 8.0;
            self.misl_ignored = false;
        }
    }

    /// One pulse of the HIT alert, in every style but blink.
    pub fn hit_pulse(&mut self) {
        self.hit_at = self.t;
        self.hit_until = self.t + alerts::PULSE_S.max(alerts::hit_lasts(&self.alert_styles.hit));
    }

    /// EJECT was sent. Not every ship can eject, so SIGNAL LOST only comes once the game says you've left the ship.
    pub fn eject_sent(&mut self) {
        let tel = self.tel();
        if !tel.live || tel.locomotion.as_deref() != Some("SEATED") || tel.ship.is_none() {
            log::info!(
                "eject: sent, but the game's telemetry can't say you're seated in a ship ({}, {:?}), so no SIGNAL LOST",
                if tel.live { "live" } else { "no telemetry" },
                tel.locomotion
            );
            self.eject_watch = None;
            return;
        }
        let ship = tel.ship.clone().unwrap_or_default();
        let seen = (tel.ship.clone(), tel.locomotion.clone().unwrap_or_default());
        log::info!(
            "eject: sent while seated in {ship}; watching for up to {:.0} s to see whether you leave it",
            crate::app::EJECT_WATCH_S
        );
        self.eject_watch = Some(EjectWatch { at: self.t, epoch: util::now(), ship, seen, events: BTreeSet::new() });
    }

    /// The editor's own tick for "I've checked the keys", and what's left on its Setup list.
    pub fn setup_left(&self) -> Option<Vec<&'static str>> {
        if !self.hardware {
            return None;
        }
        let folder = self.book.as_ref().map(|b| b.store.folder.clone()).unwrap_or_else(|| util::data().to_path_buf());
        let ticked = std::fs::read_to_string(folder.join("editor-settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Json>(&t).ok())
            .map(|v| v["keys_checked"] == serde_json::json!(true))
            .unwrap_or(false);
        Some(crate::checks::setup_left(&self.setup_state(), ticked))
    }

    /// What can be checked about your setup, for the Settings tab's Setup list and MENU.
    pub fn setup_state(&self) -> Json {
        let status = self.game_status();
        let needs_you = crate::sctelemetry::NEEDS_YOU.contains(&status.as_str());
        serde_json::json!({
            "gamelog": {"chosen": self.cfg["gamelog"]["path"].as_str().unwrap_or(""), "reading": self.gamelog.as_ref().and_then(|g| g.path()).unwrap_or_default(),
                        "problem": self.gamelog_problem},
            "telemetry": {"needs_you": needs_you, "live": self.tel().live, "status": status},
            "mfd": {"controls": self.hw.mfd.is_some(), "screen": self.mon.is_some() && !self.mon_missing,
                    "mapped": crate::util::truthy(&self.cfg["controls"]["mapped"]),
                    "calibrated": self.cfg["display"]["viewport"].is_array()},
        })
    }
}

pub fn new_crts() -> (Crt, Crt, Crt) {
    (Crt::new(Kind::Startup), Crt::new(Kind::Collapse), Crt::new(Kind::PowerDown))
}
