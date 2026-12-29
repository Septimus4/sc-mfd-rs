//! The app: owns the Core and the pages, turns MFD input into actions, keeps the screen, lights and tray icon up to
//! date, and draws each frame.
use crate::alerts;
use crate::book::{panel_popup, Book};
use crate::canvas::{Blend, Rect, Rgb, Surface};
use crate::config;
use crate::core::{new_crts, Args, Core, Label, Labels, Menu, PageId, Popup, Req, Stopwatch};

use crate::effects::{self, FxState, Rng};
use crate::gamelog::GameLog;
use crate::glow::Glow;
use crate::hangar::{self, HangarStatus};
use crate::hw::{HwEvent, InputManager};
use crate::keys::{KeySender, Keys, SharedKeys};
use crate::lights::{percent_to_level, Lights};
use crate::mirror::{self, Mirror};
use crate::pages::{CalPage, HsiPage, MenuPage, Page, ShipPage, SysPage, TestPage};
use crate::panel::{self, Store};
use crate::power::{reached_menu, GameWatch, PowerRules};
use crate::release::{self, Releases};
use crate::render::{
    apply_glow, inner_anchor, inner_edge_point, inner_lift, osb_anchor, osb_edge_point, osb_hit, rnd, Painter, BASE,
    BLACK_MARK_PX, EDGE_LINE_PX, INVERSE, MARK_PX, TINT,
};
use crate::screen::{find_screen, Screen};
use crate::sctelemetry::GameTelemetry;
use crate::ships::ShipList;
use crate::situation::{self, Situation};
use crate::sounds::{self, ButtonSounds};
use crate::startup;
use crate::styles;
use crate::telemetry::LiveTelemetry;
use crate::tray::{Item, Tray};
use crate::util::{self, Json};
use crate::window::{self, WinEvent, Window};
use crate::winmon::{self, Monitor};
use crate::wizard::MapWizard;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const HELD_ACTIONS: [&str; 6] = ["power_off", "profile_1", "profile_2", "profile_3", "mode_day", "mode_ngt"];
const NO_SCREEN_NOTICE_S: f64 = 5.0;
const NO_SCREEN_NOTICE: (&str, &str) = (
    "The MFD's screen isn't connected",
    "SC MFD is running in the tray, and will use the screen as soon as it appears. Check that DisplayLink's driver is \
     installed and both of the MFD's USB cables are plugged in. Click here to open the editor and its Setup list.",
);
const ANIMATION_FPS: f64 = 60.0;
const OFF_AGAIN_S: [f64; 3] = [2.0, 5.0, 15.0];
const MONITOR_CHECK_S: f64 = 3.0;
const KNOB_FAST_GAP_S: f64 = 0.11;
pub const PANEL_GUARD_S: f64 = 0.25;
pub const GLOW_MAX: f64 = 1.6;
const GLOW_STEP: f64 = 0.2;
const LIGHT_STEP: i64 = 10;
/// How long the button lights show the level just set before dimming again while the game isn't in front.
const LIGHTS_SHOWN_S: f64 = 3.0;
const LIGHT_HOLD_S: f64 = 0.5;
const LIGHT_REPEAT_S: f64 = 0.15;
const LIGHT_CHOICES: [i64; 6] = [0, 10, 25, 50, 75, 100];
const OFF_AFTER_CHOICES: [i64; 6] = [1, 5, 10, 15, 30, 60];
const WAKE_CHOICES: [i64; 5] = [1, 5, 10, 15, 30];
const FLASH_CHOICES: [i64; 4] = [25, 50, 75, 100];
const FADE_STEPS_HZ: f64 = 20.0;
const REFUEL_NEWS_S: f64 = 60.0;
const REFUEL_POPUP_S: f64 = 5.0;
const CLOCKS: [(&str, &str); 2] = [("12h", "12-hour, such as 9:55 PM"), ("24h", "24-hour, such as 21:55")];
const FLASH_PREVIEW_S: (f64, f64) = (1.5, 2.5);
pub const HIT_TEST_S: f64 = 2.0;
const SIGNAL_LOST_S: f64 = 5.0;
const SHIPS_KEPT: usize = 20;
pub const EJECT_WATCH_S: f64 = 3.0;
const SETTINGS_EVERY_S: f64 = 0.5;
const SETTINGS_RESEND_S: f64 = 5.0;
const FRAME_BANDS: [(f64, f64, f64); 3] = [(0.0, 10.0, 1.0), (12.0, 3.0, 0.6), (17.0, 3.0, 0.3)];
/// FLY, SHIP and FIGHT use the whole screen, so theirs is only the solid band.
const THIN_FRAME: [(f64, f64, f64); 1] = [(0.0, 8.0, 1.0)];
const POPUP_AREA: (f64, f64, f64, f64) = (0.19, 0.537, 0.81, 0.650);
pub const HIT_HOLD_S: f64 = 1.5;
const WHITE_GLOW: [(&str, f64); 2] = [("prompt", 0.18), ("prompt_fill", 0.27)];

/// A whole number from a settings file, kept within its limits.
fn whole(v: &Json, default: i64, lo: i64, hi: i64) -> i64 {
    util::num(v).map(|x| (x.trunc() as i64).clamp(lo, hi)).unwrap_or(default)
}

/// A whole number from a command, such as the 5 in "wake:5", or None.
fn number(text: &str, lo: i64, hi: i64) -> Option<i64> {
    if text.is_empty() || text.len() > 6 || !text.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|v| (lo..=hi).contains(v))
}

/// On or off, from a command: "on", "off", or nothing after the : to switch it over.
fn on_off(value: &str, now: bool) -> bool {
    match value {
        "" => !now,
        "on" => true,
        "off" => false,
        _ => now,
    }
}

fn seconds(v: &Json, default: f64, hi: f64) -> f64 {
    util::num(v).map(|x| x.clamp(0.0, hi)).unwrap_or(default)
}

fn lit(state: Option<&String>) -> bool {
    state.map(|s| s.starts_with("MINOR") || s.starts_with("MAJOR")).unwrap_or(false)
}

fn shade(c: Rgb, k: f64) -> Rgb {
    ((c.0 as f64 * k) as u8, (c.1 as f64 * k) as u8, (c.2 as f64 * k) as u8)
}

/// The pages. The App holds them apart from the Core, so a page can change the Core while it runs.
pub struct Pages {
    pub menu: MenuPage,
    pub hsi: HsiPage,
    pub sys: SysPage,
    pub ship: ShipPage,
    pub test: TestPage,
    pub cal: CalPage,
    pub map: MapWizard,
}

impl Pages {
    pub fn get(&mut self, id: PageId) -> &mut dyn Page {
        match id {
            PageId::Menu => &mut self.menu,
            PageId::Hsi => &mut self.hsi,
            PageId::Sys => &mut self.sys,
            PageId::Ship => &mut self.ship,
            PageId::Test => &mut self.test,
            PageId::Cal => &mut self.cal,
            PageId::Map => &mut self.map,
        }
    }
    pub fn at(&self, id: PageId) -> &dyn Page {
        match id {
            PageId::Menu => &self.menu,
            PageId::Hsi => &self.hsi,
            PageId::Sys => &self.sys,
            PageId::Ship => &self.ship,
            PageId::Test => &self.test,
            PageId::Cal => &self.cal,
            PageId::Map => &self.map,
        }
    }
}

pub struct App {
    pub c: Core,
    pub pages: Pages,
    pub panel: Surface,
    win: Option<Window>,
    mirror_no: Option<u64>,
    mirror_image: Option<Surface>,
    mirror_view: Option<(f64, f64)>,
    started: bool,
    /// a handle on this MFD's key sender to give to the other MFDs (when it's the real one)
    keys_handle: Option<SharedKeys>,
    /// the game watch the first MFD made, until start() uses it
    given_watch: Option<GameWatch>,
    /// the other WINCTRL panels (MCDU, UFC + HUD), run by the first MFD
    desk: Option<crate::desk::Desk>,
    /// The page being drawn, its glow, and the finished picture. They're kept from frame to frame: only what changed is
    /// worked out again, and nothing is copied when nothing did.
    sym: Surface,
    glow: Glow,
    finished: Surface,
    finish: Option<Finish>,
    /// where the finished picture is on the panel (x, y, size), if that's what the panel shows
    placed: Option<(i32, i32, i32)>,
    /// the panel before this one, to draw the next on and to see whether it's any different
    spare: Surface,
    /// when a frame was last sent to the screen: one that hasn't changed isn't sent again (but at least every
    /// SHOW_AGAIN_S, in case the window was covered)
    shown_at: f64,
    /// for the debug log: what frames cost (see FrameStats)
    stats: FrameStats,
    /// when (c.t) a button, key or click last came in, and when the picture was last drawn
    last_input: f64,
    drawn_at: f64,
}

/// While nothing happens (no input for INPUT_BUSY_S, no telemetry, no animation or alert), the picture is drawn this
/// often rather than at the full frame rate: it changes about once a second then (the clock). Input is still read at
/// the full rate, and the first frame after it is drawn at once.
const IDLE_DRAW_S: f64 = 0.2;
const INPUT_BUSY_S: f64 = 2.0;

/// What this MFD's frames cost, logged (with -v) every STATS_S: how many were drawn, how many needed the glow worked
/// out again, how many were sent to the screen, and the time spent.
#[derive(Default)]
struct FrameStats {
    since: f64,
    frames: u32,
    drawn: u32,
    glows: u32,
    whole: u32,
    sent: u32,
    busy_s: f64,
    update_s: f64,
    show_s: f64,
}

const STATS_S: f64 = 10.0;

/// A frame that hasn't changed is still sent to the screen this often.
const SHOW_AGAIN_S: f64 = 1.0;

/// How much of the finished page is different from the last one.
#[derive(PartialEq)]
enum New {
    Nothing,
    /// only where the glow says so (Glow::changed)
    Parts,
    All,
}

/// Everything that's put on a page after its glow, apart from messages. When this and the glow are the same as last
/// time, so is the picture.
#[derive(PartialEq)]
struct Finish {
    alert: bool,
    soft_areas: Vec<(Rect, f64)>,
    fx_boxes: Vec<(Rect, f64)>,
    intensity: f64,
}

/// What every MFD shares. The first MFD makes it all; the others are given it (see App::shared).
pub struct Shared {
    pub game_tlm: Option<Arc<GameTelemetry>>,
    pub ship_list: Arc<ShipList>,
    pub releases: Arc<Releases>,
    pub hangar: Option<Arc<HangarStatus>>,
    pub gamelog: Option<Arc<GameLog>>,
    pub keys: Option<SharedKeys>,
    pub game_watch: Option<GameWatch>,
}

impl App {
    /// cfg = the settings. keys = what to use instead of the real key sender. store = where your panels are; without
    /// one, the buttons come from cfg and there's only one panel.
    pub fn new(args: Args, cfg: Json, keys: Option<Box<dyn Keys>>, store: Option<Store>) -> App {
        Self::new_station(args, cfg, keys, store, 0, 1, None)
    }

    /// MFD number `station` (0-based) of `stations`. Every MFD but the first is given what the first one made, so
    /// there's one telemetry stream, one Game.log reader and one key queue however many MFDs there are.
    pub fn new_station(
        args: Args,
        cfg: Json,
        keys: Option<Box<dyn Keys>>,
        store: Option<Store>,
        station: usize,
        stations: usize,
        shared: Option<Shared>,
    ) -> App {
        let snapshot = args.snapshot.is_some();
        let mut cfg = cfg;
        let folder = store.as_ref().map(|s| s.folder.clone()).unwrap_or_else(|| util::data().to_path_buf());
        let st = if snapshot { json!({}) } else { config::load_state_in(&folder) };
        let profile = config::switch_position(&st);
        let mut book = store.map(|s| Book::new(s, st.get("panels")));
        let (mut panel_id, mut panel_used) = (None, None);
        if let Some(b) = &mut book {
            let id = b.at(&profile.to_string());
            let p = b.panel(&id).cloned().unwrap_or_else(|| json!({}));
            panel::apply_for(&p, &mut cfg);
            panel_id = Some(id);
            panel_used = Some(p);
        }
        let style = styles::clean(&cfg["style"]);
        let hardware = !(snapshot || args.window);
        let background = hardware && args.background;
        let pcfg = cfg["power"].clone();
        let power = PowerRules::new(
            hardware && pcfg["auto"].as_bool().unwrap_or(true),
            whole(&pcfg["off_after_min"], 5, 1, 1440) as f64,
            whole(&pcfg["wake_min"], 5, 1, 1440) as f64,
            util::mono(),
            !background,
            pcfg["down_on_close"] != json!(false),
        );
        let ships: Vec<String> = st["ships"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .take(SHIPS_KEPT)
                    .collect()
            })
            .unwrap_or_default();
        let flash = cfg["alert_lights"]["flash"].as_i64().filter(|f| FLASH_CHOICES.contains(f)).unwrap_or(0);
        let backlight = if st["backlight"].is_null() {
            None
        } else {
            util::num(&st["backlight"]).map(|v| (v as i64).clamp(1, 100) as u32)
        };
        let profile_pages: BTreeMap<u8, String> = st["profile_pages"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        Some((k.parse::<u8>().ok().filter(|n| (1..=3).contains(n))?, v.as_str()?.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let tcfg = &cfg["telemetry"];
        let game_tlm = match &shared {
            Some(sh) => sh.game_tlm.clone(),
            None if tcfg["enabled"] != json!(false) => {
                let text = |key: &str| tcfg[key].as_str().unwrap_or("");
                Some(GameTelemetry::new(text("address"), text("passphrase")))
            }
            None => None,
        };
        let ship_list = match &shared {
            Some(sh) => sh.ship_list.clone(),
            None => ShipList::new(
                util::data(),
                hardware,
                cfg["ships"]["enabled"] != json!(false),
                cfg["ships"]["update"] != json!(false),
            ),
        };
        let tel = LiveTelemetry::new(game_tlm.clone(), Some(ship_list.clone()));
        let releases = match &shared {
            Some(sh) => sh.releases.clone(),
            None => Releases::new(hardware, cfg["updates"]["check"] != json!(false)),
        };
        let hw = InputManager::for_station(&cfg, station);
        let (keys, keys_handle): (Box<dyn Keys>, Option<SharedKeys>) =
            match (keys, shared.as_ref().and_then(|sh| sh.keys.as_ref())) {
                (Some(k), _) => (k, None),
                (None, Some(theirs)) => (Box::new(theirs.share()), Some(theirs.share())),
                (None, None) => {
                    let mine = SharedKeys::new(KeySender::new(
                        util::f(&cfg, &["sc_keys", "hold_ms"], 60.0),
                        25.0,
                        util::f(&cfg, &["sc_keys", "max_hold_s"], 2.0),
                    ));
                    let handle = mine.share();
                    (Box::new(mine), Some(handle))
                }
            };
        let scfg = &cfg["sounds"];
        let sounds =
            ButtonSounds::new(if snapshot { Some("off") } else { scfg["style"].as_str() }, scfg["volume"].as_i64());
        let hcfg = &cfg["hangar"];
        let hangar = match &shared {
            Some(sh) => sh.hangar.clone(),
            None if hcfg["enabled"] != json!(false) => Some(HangarStatus::new(
                util::f(hcfg, &["refresh_hours"], 6.0),
                !snapshot && hcfg["update"] != json!(false),
            )),
            None => None,
        };
        let gcfg = &cfg["gamelog"];
        let gamelog = match &shared {
            Some(sh) => sh.gamelog.clone(),
            None if gcfg["enabled"] != json!(false) => Some(GameLog::new(gcfg["path"].as_str().unwrap_or(""))),
            None => None,
        };
        let given_watch = shared.as_ref().and_then(|sh| sh.game_watch.clone());
        let paint = Painter::new(&cfg["colors"], 1.0);
        let hint_paint = Painter::new(&json!({"fg": [110, 110, 110]}), 1.0);
        let glow = util::num(&st["glow"])
            .or_else(|| util::num(&cfg["display"]["glow"]))
            .map(|g| g.clamp(0.0, GLOW_MAX))
            .unwrap_or(0.8);
        let brt = seconds(&st.get("brt").cloned().unwrap_or(json!(1.0)), 1.0, 1.0).max(0.05);
        let (crt_up, crt_off, crt_down) = new_crts();
        let fx_live = !snapshot || args.editor;
        let alert_styles = alerts::clean(&cfg["alerts"]);
        let c = Core {
            station,
            stations: stations.max(1),
            folder,
            cfg,
            profile,
            book,
            panel_id,
            panel_used,
            panel_guard: -1.0,
            left_out: 0,
            style,
            window_mode: args.window,
            running: true,
            t: 0.0,
            brt,
            off_switch: false,
            glow,
            stopwatch: Stopwatch::new(0.0),
            hardware,
            background,
            power,
            lights: whole(&st["lights"], 50, 0, 100),
            night: st["night"] == json!(true),
            ships_seen: ships,
            alert_flash: flash,
            flash_preview_at: -99.0,
            backlight,
            game_watch: None,
            mfd_screen: None,
            mfd_lights: None,
            tray: None,
            restore_on_exit: true,
            light_repeat: None,
            lights_shown_until: 0.0,
            mon_missing: false,
            no_screen_notice_at: None,
            starts_with_windows: Arc::new(AtomicBool::new(false)),
            signal_lost_until: -1.0,
            eject_watch: None,
            settings_sent: None,
            settings_found: 0,
            settings_at: -99.0,
            settings_sent_at: -99.0,
            gamelog_problem: String::new(),
            maker_colors: None,
            next_tray: 0.0,
            crt: crt_up,
            crt_off,
            crt_down,
            mfd_was_on: None,
            ready_session: None,
            off_again: Vec::new(),
            knob_last: -9.0,
            knob_dir: 0,
            profile_pages,
            popup: None,
            osb_flash: (0, -1.0),
            inner_flash: (0, -1.0),
            hit_until: -1.0,
            hit_at: -99.0,
            hit_test_until: -1.0,
            hit_lit: false,
            alert_styles,
            misl_ignored: false,
            misl_alert: false,
            misl_preview_until: -1.0,
            prev_page: None,
            page: PageId::Menu,
            soft_areas: RefCell::new(Vec::new()),
            fx_boxes: RefCell::new(Vec::new()),
            mon: None,
            dirty_at: None,
            mirror: None,
            mirroring: false,
            next_mon_check: MONITOR_CHECK_S,
            map_autostarted: false,
            game_tlm,
            ship_list,
            tel: Box::new(tel),
            releases,
            hw,
            keys,
            held: BTreeSet::new(),
            sounds,
            sound_result: None,
            refuel_seen: None,
            hangar,
            gamelog,
            paint,
            hint_paint,
            fx: FxState::new(fx_live),
            situation: Situation::new(),
            story: Default::default(),
            auto_live: !snapshot,
            by_hand: None,
            panel_size: (768, 1024),
            show_hidden_area: false,
            req: Vec::new(),
            zone: None,
            hangar_fake: None,
            active_override: None,
            no_save: snapshot,
            preview_opens: None,
            ship_paused: false,
            ship_widgets: crate::layout::default(),
            page_prompting: false,
            args,
        };
        let mut c = c;
        let pages = Pages {
            menu: MenuPage::new(),
            hsi: HsiPage::new(),
            sys: SysPage,
            ship: ShipPage::new(&mut c),
            test: TestPage::new(),
            cal: CalPage::new(),
            map: MapWizard::new(),
        };
        App {
            c,
            pages,
            panel: Surface::new(768, 1024),
            win: None,
            mirror_no: None,
            mirror_image: None,
            mirror_view: None,
            started: false,
            keys_handle,
            given_watch,
            desk: None,
            sym: Surface::new(0, 0),
            glow: Glow::default(),
            finished: Surface::new(0, 0),
            finish: None,
            placed: None,
            spare: Surface::new(0, 0),
            shown_at: f64::NEG_INFINITY,
            stats: FrameStats::default(),
            last_input: 0.0,
            drawn_at: f64::NEG_INFINITY,
        }
    }

    fn page(&self) -> &dyn Page {
        self.pages.at(self.c.page)
    }

    /// What the other MFDs share with this one. Call it on the first MFD, after start().
    pub fn shared(&self) -> Shared {
        Shared {
            game_tlm: self.c.game_tlm.clone(),
            ship_list: self.c.ship_list.clone(),
            releases: self.c.releases.clone(),
            hangar: self.c.hangar.clone(),
            gamelog: self.c.gamelog.clone(),
            keys: self.keys_handle.as_ref().map(|k| k.share()),
            game_watch: self.c.game_watch.clone(),
        }
    }

    /// "MFD 2" etc., for the log and window titles.
    pub fn label(&self) -> String {
        format!("MFD {}", self.c.station + 1)
    }

    // ---- setup ----

    pub fn start(&mut self) {
        self.open_display();
        if !self.c.args.editor {
            self.c.hw.start();
        }
        if self.c.hardware {
            self.start_hardware();
        }
        // the shared services are started once, by the first MFD
        let first = self.c.primary();
        if let Some(h) = &self.c.hangar {
            if self.c.args.snapshot.is_none() && first {
                h.start();
            }
        }
        if self.c.args.snapshot.is_none() && first {
            self.c.ship_list.start();
            self.c.releases.start();
        }
        if let Some(g) = &self.c.gamelog {
            if self.c.args.snapshot.is_some() {
                g.poll();
            } else if first {
                g.start();
            }
        }
        if let Some(g) = &self.c.game_tlm {
            if self.c.args.snapshot.is_none() && first {
                g.start();
            }
        }
        self.started = true;
        if self.c.args.map {
            self.goto(PageId::Map, true);
        } else {
            let first = self.c.page;
            self.pages.get(first).on_enter(&mut self.c);
            self.go_home();
        }
        self.c.sounds.prepare();
        self.process();
    }

    fn open_display(&mut self) {
        if self.c.args.snapshot.is_some() || self.c.args.editor {
            self.set_panel(768, 1024, true);
            return;
        }
        if self.c.background {
            match find_screen(&self.c.cfg["display"]["monitor"], self.c.station) {
                None => self.open_hidden(),
                Some(mon) => self.open_fullscreen(mon),
            }
            return;
        }
        let mons = winmon::list_monitors();
        if self.c.primary() {
            for m in &mons {
                log::info!("monitor: {m}");
            }
        }
        let mon = if self.c.window_mode {
            None
        } else {
            winmon::pick_monitor_nth(&mons, &self.c.cfg["display"]["monitor"], self.c.station)
        };
        if let Some(mon) = mon {
            self.open_fullscreen(mon);
        } else if self.c.window_mode {
            self.open_window(&mons);
        } else {
            self.open_hidden();
            self.c.no_screen_notice_at = Some(self.c.t + NO_SCREEN_NOTICE_S);
        }
    }

    fn set_panel(&mut self, w: i32, h: i32, hidden_area: bool) {
        config::fit_screen(&mut self.c.cfg, w, h);
        self.c.panel_size = (w, h);
        self.c.show_hidden_area = hidden_area;
        self.panel = Surface::new(w, h);
        self.placed = None;
    }

    fn open_window(&mut self, mons: &[Monitor]) {
        self.c.window_mode = true;
        self.set_panel(768, 1024, true);
        let prim = mons.iter().find(|m| m.primary);
        // with several MFDs, the windows sit side by side and are made small enough that they all fit
        let n = self.c.stations.max(1) as f64;
        let tall = prim.map(|m| (m.h - 120) as f64).unwrap_or(900.0) / 1024.0;
        let wide = (prim.map(|m| (m.w - 40) as f64).unwrap_or(1880.0) - 32.0 * n) / (768.0 * n);
        let k = tall.min(if n > 1.0 { wide } else { 1.0 }).min(1.0);
        let title = if self.c.stations > 1 {
            format!("SC MFD {} - {} window preview", env!("CARGO_PKG_VERSION"), self.label())
        } else {
            format!("SC MFD {} - window preview", env!("CARGO_PKG_VERSION"))
        };
        let (w, h) = (rnd(768.0 * k), rnd(1024.0 * k));
        self.win = Window::windowed(&title, w, h);
        if let (Some(win), Some(m), true) = (&self.win, prim, self.c.stations > 1) {
            // the frame adds a little to each window; leave a gap for it
            win.place(m.x + 20 + self.c.station as i32 * (w + 16 + 16), m.y + 30);
        }
    }

    fn open_hidden(&mut self) {
        log::info!("{} screen not connected: waiting for it in the tray", self.label());
        self.set_panel(768, 1024, false);
        self.win = None;
    }

    fn open_fullscreen(&mut self, mon: Monitor) {
        log::info!("{} uses screen {mon}", self.label());
        let d = &self.c.cfg["display"];
        let (topmost, no_activate) = (d["topmost"] != json!(false), d["no_activate"] != json!(false));
        self.set_panel(mon.w, mon.h, false);
        self.win = Window::fullscreen(&mon, topmost, no_activate);
        self.c.mon = Some(mon);
    }

    /// Follow the MFD screen if Windows moves or re-sizes it, or it's unplugged and plugged back in.
    fn check_monitor(&mut self) {
        if !self.c.hardware {
            return;
        }
        let setting = self.c.cfg["display"]["monitor"].clone();
        let mon = if self.c.mon.is_none() {
            find_screen(&setting, self.c.station)
        } else {
            winmon::pick_monitor_nth(&winmon::list_monitors(), &setting, self.c.station)
        };
        let Some(mon) = mon else {
            if self.c.mon.is_some() && !self.c.mon_missing {
                log::info!("MFD screen disconnected");
                self.c.mon_missing = true;
            }
            return;
        };
        let came_back = self.c.mon_missing || self.c.mon.is_none();
        self.c.mon_missing = false;
        if came_back {
            log::info!("MFD screen connected");
            self.refresh_devices();
        }
        let Some(old) = self.c.mon.clone() else {
            self.open_fullscreen(mon);
            return;
        };
        let moved = (mon.x, mon.y, mon.w, mon.h) != (old.x, old.y, old.w, old.h);
        if !(moved || came_back) {
            return;
        }
        if moved {
            log::info!("MFD screen changed to {mon} - moving window");
        }
        if (mon.w, mon.h) != self.c.panel_size || self.win.is_none() {
            self.open_fullscreen(mon);
        } else {
            let d = &self.c.cfg["display"];
            let (topmost, no_activate) = (d["topmost"] != json!(false), d["no_activate"] != json!(false));
            if let Some(w) = &mut self.win {
                w.move_to(&mon, topmost, no_activate);
            }
            self.c.mon = Some(mon);
        }
    }

    // ---- display state ----

    pub fn display_on(&self) -> bool {
        (self.c.power.on || self.c.crt_down.active()) && !self.c.off_switch && self.c.brt > 0.0
    }

    /// How bright the picture is drawn: the BRT level within the day range, or at NGT the night range (as on the
    /// F/A-18's displays, NIGHT gives a lower brightness range).
    fn intensity(&self) -> f64 {
        let (range, lo, hi) = if self.c.night { ("night", 0.08, 0.45) } else { ("day", 0.35, 1.0) };
        let r = &self.c.cfg["brightness"][range];
        let lo = r.get(0).and_then(|v| v.as_f64()).unwrap_or(lo);
        let hi = r.get(1).and_then(|v| v.as_f64()).unwrap_or(hi);
        let f = lo + (hi - lo) * self.c.brt;
        if self.page().force_on() {
            f.max(0.6)
        } else {
            f
        }
    }

    /// One encoder click. Clicks arriving at the encoder's fastest rate mean a fast spin: each counts for several.
    fn knob_turn(&mut self, d: i32) {
        let now = util::mono();
        let gap = if d == self.c.knob_dir { now - self.c.knob_last } else { 9.0 };
        self.c.knob_last = now;
        self.c.knob_dir = d;
        let fast = (util::f(&self.c.cfg, &["brightness", "knob_accel"], 3.0) as i32).max(1);
        self.step_brt(d * if gap < KNOB_FAST_GAP_S { fast } else { 1 });
    }

    fn step_brt(&mut self, d: i32) {
        let steps = (util::f(&self.c.cfg, &["brightness", "steps"], 20.0) as i32).max(1);
        if !self.c.power.on {
            self.c.power.set(true, util::mono());
        }
        let mapped = self.c.hw.mapped_actions();
        let can_off = util::truthy(&self.c.cfg["brightness"]["knob_turns_off"])
            || !(mapped.contains("brt_push") || mapped.contains("power_off"));
        let lowest = if can_off { 0 } else { 1 };
        let now = util::pyround(self.c.brt * steps as f64) as i32;
        self.c.brt = (now + d).clamp(lowest, steps) as f64 / steps as f64;
        self.popup_brt();
        self.c.mark_dirty();
    }

    fn set_brt_axis(&mut self, v: f64, m: &Json, quiet: bool) {
        let mut v01 = (v + 1.0) / 2.0;
        if util::truthy(&m["invert"]) {
            v01 = 1.0 - v01;
        }
        let thr = util::f(&self.c.cfg, &["brightness", "axis_off_threshold"], 0.05);
        let new = if v01 < thr { 0.0 } else { ((v01 - thr) / (1.0 - thr).max(1e-6)).clamp(0.01, 1.0) };
        if (new - self.c.brt).abs() > 0.004 {
            self.c.brt = new;
            if !self.c.power.on {
                self.c.power.set(true, util::mono());
            }
            if !quiet {
                self.popup_brt();
            }
            self.c.mark_dirty();
        }
    }

    /// A knob (an axis) sets the button lights: all the way down is off. Turning it wakes the MFD, like a button.
    fn set_lights_axis(&mut self, v: f64, m: &Json, quiet: bool) {
        let mut v01 = (v + 1.0) / 2.0;
        if util::truthy(&m["invert"]) {
            v01 = 1.0 - v01;
        }
        let thr = util::f(&self.c.cfg, &["brightness", "axis_off_threshold"], 0.05);
        let new = if v01 < thr {
            0
        } else {
            (((v01 - thr) / (1.0 - thr).max(1e-6)) * 100.0).round().clamp(1.0, 100.0) as i64
        };
        if new != self.c.lights {
            self.c.lights = new;
            if !quiet {
                self.c.lights_shown_until = self.c.t + LIGHTS_SHOWN_S;
                if !self.c.power.on {
                    self.c.power.set(true, util::mono());
                }
                self.c.popup = Some((Popup::Lights, self.c.t + 1.5));
            }
            self.c.mark_dirty();
        }
    }

    /// Button lights one step brighter (+1) or dimmer (-1), down to off.
    fn step_lights(&mut self, d: i64) {
        if !self.c.power.on {
            return;
        }
        let l = self.c.lights;
        let down = (l + LIGHT_STEP - 1).div_euclid(LIGHT_STEP);
        let steps = if d > 0 { l / LIGHT_STEP + 1 } else { down - 1 };
        self.c.lights = (steps * LIGHT_STEP).clamp(0, 100);
        self.c.lights_shown_until = self.c.t + LIGHTS_SHOWN_S;
        self.c.popup = Some((Popup::Lights, self.c.t + 1.5));
        self.c.mark_dirty();
    }

    // ---- screen power, button lights and tray icon ----

    fn start_hardware(&mut self) {
        let gw = match self.given_watch.take() {
            Some(theirs) => theirs,
            None => {
                let gw = GameWatch::new();
                gw.start();
                gw
            }
        };
        self.c.game_watch = Some(gw);
        self.c.mfd_screen = Some(Screen::new(&self.c.cfg["display"]["monitor"], self.c.station));
        self.c.mfd_lights = Some(Lights::new(&self.c.cfg["device"], self.c.stations));
        // one tray icon, one Show on MFD and one startup check, on the first MFD
        if self.c.primary() {
            self.c.tray = Some(Tray::new("SC MFD"));
            let m = Mirror::new();
            m.start();
            self.c.mirror = Some(m);
            let flag = self.c.starts_with_windows.clone();
            std::thread::Builder::new()
                .name("startup".into())
                .spawn(move || flag.store(startup::is_on(), Ordering::SeqCst))
                .ok();
            self.desk = Some(crate::desk::Desk::new(&self.c.cfg));
        }
        self.update_power();
        self.plan_off_again();
        if let Some(t) = &mut self.c.tray {
            t.start();
        }
    }

    /// Apply the on/off rules to the screen and lights, and keep the tray icon up to date.
    fn update_power(&mut self) {
        if !self.c.hardware || self.c.game_watch.is_none() {
            return;
        }
        let commands = self.c.tray.as_ref().map(|t| t.poll()).unwrap_or_default();
        for command in commands {
            self.on_tray(&command);
            self.c.next_tray = 0.0;
        }
        self.update_mirror();
        self.update_settings();
        let now = util::mono();
        let (was_on, game_was_running) = (self.c.power.on, self.c.power.game);
        let ready = self.game_ready();
        self.c.power.update(now, ready);
        if self.c.power.on != was_on {
            log::info!("MFD {}", self.c.power.describe(now).to_lowercase());
        }
        let mut on = self.c.power.on && !self.c.off_switch;
        let turned_on = on && self.c.mfd_was_on == Some(false);
        let game_started = self.c.power.game == Some(true) && game_was_running != Some(true);
        let game_closed = game_was_running == Some(true) && self.c.power.game == Some(false);
        if game_closed && was_on && !self.c.power.on && self.c.mfd_was_on == Some(true) && self.c.power.down_on_close {
            self.stop_animation("Star Citizen closed");
            self.c.crt_down.start(0.0);
            log::info!("Star Citizen closed, so the MFD powers down: the picture collapses first");
        } else if self.c.crt_down.active() && (self.c.power.on || self.c.off_switch) {
            self.c.crt_down.stop();
        }
        on = on || self.c.crt_down.active();
        self.c.mfd_was_on = Some(on);
        if !on {
            self.stop_animation("the MFD was turned off");
        } else if (turned_on || game_started) && self.c.cfg["startup_animation"]["enabled"] != json!(false) {
            self.play_startup(if game_started { "Star Citizen is ready" } else { "turned on" });
        }
        let level = self.light_level(on);
        if let Some(s) = &self.c.mfd_screen {
            s.set(on, self.c.backlight);
        }
        if let Some(l) = &self.c.mfd_lights {
            l.set(level);
        }
        if self.c.t >= self.c.next_tray {
            self.c.next_tray = self.c.t + 0.5;
            let tip = format!("SC MFD - {}", self.status());
            let menu = self.tray_menu();
            if let Some(t) = &self.c.tray {
                t.show(&tip, menu, on);
            }
        }
    }

    /// The button lights' level: your usual one, or following a HIT or missile alert if you've chosen that.
    fn light_level(&self, on: bool) -> u8 {
        let c = &self.c;
        if !on {
            return 0;
        }
        if c.alert_flash != 0 && c.t >= c.signal_lost_until && !effects::alerts_hidden(c) {
            let bright = percent_to_level(c.alert_flash as f64) as f64;
            let since = c.t - c.flash_preview_at;
            let hit = c.alert_styles.hit.as_str();
            let fade =
                util::pyround(bright * alerts::missile_light((c.t * FADE_STEPS_HZ).floor() / FADE_STEPS_HZ)) as u8;
            if c.misl_alert {
                return fade;
            }
            if c.t < c.hit_until {
                return util::pyround(bright * alerts::hit_level(hit, c.t - c.hit_at, c.t)) as u8;
            }
            if since < FLASH_PREVIEW_S.0 {
                return util::pyround(bright * alerts::hit_level(hit, since % alerts::PULSE_S, c.t)) as u8;
            }
            if since < FLASH_PREVIEW_S.0 + FLASH_PREVIEW_S.1 {
                return fade;
            }
        }
        // at NGT the button lights are a third of their level, as the screen drops to its night range
        let lights = if c.night { (c.lights as f64 / 3.0).round() } else { c.lights as f64 };
        if c.t < c.lights_shown_until {
            return percent_to_level(lights);
        }
        effects::light_level(c, percent_to_level(lights), percent_to_level(lights.min(LIGHT_STEP as f64)))
    }

    // ---- saved panels and Show on MFD ----

    pub fn go_home(&mut self) {
        if let Some(b) = &self.c.book {
            let id = b.at(&self.c.profile.to_string());
            self.show_panel(&id, true);
        } else {
            let p = self.c.profile;
            let name = self
                .c
                .profile_pages
                .get(&p)
                .cloned()
                .unwrap_or_else(|| self.c.profile_cfg(p)["home"].as_str().unwrap_or("MENU").to_string());
            self.goto(PageId::from_name(&name).unwrap_or(PageId::Menu), true);
        }
    }

    /// Show one of your panels. Nothing carries over from the last one.
    pub fn show_panel(&mut self, panel_id: &str, quiet: bool) {
        if Some(panel_id) != self.c.panel_id.as_deref() || self.c.page != PageId::Ship {
            self.c.osb_flash = (0, -1.0);
            self.c.inner_flash = (0, -1.0);
            self.c.panel_guard = self.c.t + PANEL_GUARD_S;
        }
        self.load_panel(panel_id);
        if self.c.page != PageId::Ship {
            self.goto(PageId::Ship, true);
        }
        if !quiet {
            self.popup_panel();
        }
        self.c.mark_dirty();
    }

    fn load_panel(&mut self, panel_id: &str) {
        let Some(panel) = self.c.book.as_ref().and_then(|b| b.panel(panel_id).cloned()) else { return };
        if Some(panel_id) != self.c.panel_id.as_deref() {
            self.pages.ship.forget(&mut self.c);
        }
        if Some(panel_id) != self.c.panel_id.as_deref() || Some(&panel) != self.c.panel_used.as_ref() {
            self.c.panel_id = Some(panel_id.to_string());
            self.c.panel_used = Some(panel.clone());
            self.use_panel(&panel);
        }
    }

    fn popup_panel(&mut self) {
        let pos = self.c.profile.to_string();
        let name = self.c.panel_used.as_ref().and_then(|p| p["name"].as_str()).unwrap_or("").to_string();
        let place = self.c.book.as_ref().and_then(|b| b.place(&pos));
        let mut text = panel_popup(&pos, &name, place);
        if self.c.left_out > 0 {
            text += &format!("\nNO ROOM FOR {}", self.c.left_out);
        }
        self.c.popup_text(&text, 1.5);
    }

    /// Open any of your panels, from a button or MENU.
    pub fn open_panel(&mut self, panel_id: &str) {
        if let Some(list) = &mut self.c.preview_opens {
            list.push(panel_id.to_string());
            return;
        }
        if !self.c.book.as_ref().map(|b| b.has(panel_id)).unwrap_or(false) {
            self.c.popup_text(if panel_id.is_empty() { "NO PANEL CHOSEN" } else { "PANEL NOT FOUND" }, 1.5);
            return;
        }
        self.c.by_hand = Some(self.c.situation.now.clone());
        let pos = self.c.profile.to_string();
        if let Some(b) = &mut self.c.book {
            b.open(&pos, panel_id);
        }
        self.show_panel(panel_id, false);
    }

    /// Put a panel on this switch position. Saved straight away.
    fn put_here(&mut self, panel_id: &str) {
        self.c.by_hand = Some(self.c.situation.now.clone());
        let pos = self.c.profile.to_string();
        let r = self.c.book.as_mut().map(|b| b.put_here(&pos, panel_id)).unwrap_or(Err("no panels".into()));
        if let Err(e) = r {
            log::error!("couldn't put {panel_id} on position {pos}: {e}");
            self.follow_book();
            self.c.popup_text("COULDN'T SAVE THAT", 2.5);
            return;
        }
        log::info!("put {panel_id} on switch position {pos}");
        self.show_panel(panel_id, true);
        let name = self.c.panel_used.as_ref().and_then(|p| p["name"].as_str()).unwrap_or("").to_string();
        self.c.popup_text(&format!("{name}\nIS NOW ON {pos}"), 2.5);
    }

    /// SYM: the next or previous panel on this position. From another page, it just goes back to the panel.
    fn step_panel(&mut self, by: i32) {
        let pos = self.c.profile.to_string();
        let on_panel = self.c.page == PageId::Ship;
        // on its own on this position, FLY, SHIP or FIGHT turns its own pages
        if on_panel && self.pages.ship.view.is_some() && self.c.book.as_ref().is_some_and(|b| b.alone(&pos)) {
            self.pages.ship.turn_page(&self.c, by);
            return;
        }
        if on_panel {
            self.c.by_hand = Some(self.c.situation.now.clone());
        }
        let Some(b) = &mut self.c.book else { return };
        let id = if on_panel { b.step(&pos, by) } else { b.at(&pos) };
        self.show_panel(&id, false);
    }

    // ---- panels that change by themselves ----

    fn auto_want(&self, position: &str) -> Option<String> {
        let now = self.c.situation.now.as_ref()?;
        if !self.c.auto_live
            || self.c.cfg["auto_panels"]["enabled"] == json!(false)
            || !(now.where_ == "seat" || now.where_ == "foot")
        {
            return None;
        }
        self.c.book.as_ref()?.best(position, now)
    }

    fn auto_waits(&self) -> bool {
        let c = &self.c;
        let page = &self.pages.ship;
        c.page != PageId::Ship
            || c.mirroring
            || c.t < c.panel_guard
            || c.held.iter().any(|a| !HELD_ACTIONS.contains(&a.as_str()))
            || page.prompting(c)
            || page.warning_up(c)
            || page.busy()
            || c.t < c.signal_lost_until
            || c.fx.dead.is_some()
    }

    fn update_auto(&mut self) {
        if let Some(by) = &self.c.by_hand {
            if *by == self.c.situation.now {
                return;
            }
            self.c.by_hand = None;
        }
        let pos = self.c.profile.to_string();
        let Some(want) = self.auto_want(&pos) else { return };
        let at = self.c.book.as_ref().map(|b| b.at(&pos)).unwrap_or_default();
        if (want == at && Some(&want) == self.c.panel_id.as_ref()) || self.auto_waits() {
            return;
        }
        let name = self.c.book_panel_name(&want);
        log::info!(
            "auto panel: {}, so position {pos} shows {name}",
            self.c.situation.now.as_ref().map(situation::describe).unwrap_or_default()
        );
        if let Some(b) = &mut self.c.book {
            b.choose(&pos, &want);
        }
        self.show_panel(&want, false);
    }

    fn remember_ship(&mut self) {
        let Some(now) = &self.c.situation.now else { return };
        let Some(ship) = now.ship.clone().filter(|_| now.where_ == "seat") else { return };
        if self.c.args.snapshot.is_some() || self.c.ships_seen.first() == Some(&ship) {
            return;
        }
        let mut list = vec![ship.clone()];
        list.extend(self.c.ships_seen.iter().filter(|s| **s != ship).take(SHIPS_KEPT - 1).cloned());
        self.c.ships_seen = list;
        self.c.mark_dirty();
    }

    /// Something changed in your library, or on the switch.
    fn follow_book(&mut self) {
        let Some(b) = &self.c.book else { return };
        let id = b.at(&self.c.profile.to_string());
        let same = Some(&id) == self.c.panel_id.as_ref();
        if same && b.panel(&id) == self.c.panel_used.as_ref() {
            return;
        }
        log::info!("your panels changed, so the MFD is using the new version");
        if self.c.page == PageId::Ship && !same {
            let quiet = self.c.mirroring;
            self.show_panel(&id, quiet);
            return;
        }
        self.load_panel(&id);
        if self.c.page == PageId::Ship && !self.c.mirroring {
            self.c.popup_text("PANEL UPDATED", 1.5);
        }
    }

    /// Use a changed panel straight away.
    pub fn use_panel(&mut self, panel: &Json) {
        self.c.left_out = if self.c.args.editor {
            // the editor shows a panel as it's saved
            panel::apply(panel, &mut self.c.cfg);
            0
        } else {
            panel::apply_for(panel, &mut self.c.cfg)
        };
        self.recolor();
        self.c.style = styles::clean(&panel["style"]);
        self.pages.ship.reload(&mut self.c);
    }

    /// The panel's colors, and the accent of the ship's maker if there's one to show.
    fn recolor(&mut self) {
        let c = &mut self.c;
        if let Some(colors) = c.cfg["colors"].as_object() {
            for (k, v) in colors {
                if let Some(color) = crate::render::rgb_of(v) {
                    c.paint.colors.insert(k.clone(), color);
                }
            }
        }
        for (name, color) in c.maker_colors.map(panel::maker_colors).unwrap_or_default() {
            c.paint.colors.insert(name.to_string(), color);
        }
    }

    /// With "ship_colors" on, the panel's accent is the color of whoever made the ship you're in.
    fn follow_maker(&mut self) {
        let on = self.c.cfg["ship_colors"]["enabled"] == json!(true);
        let tel = self.c.tel();
        let maker = tel.maker.as_deref().filter(|_| on && tel.live && tel.ship.is_some()).and_then(panel::maker);
        if maker != self.c.maker_colors {
            self.c.maker_colors = maker;
            self.recolor();
        }
    }

    /// Why the editor's preview can't be shown right now, or "".
    fn mirror_blocked(&self) -> &'static str {
        let running = self.c.game_watch.as_ref().and_then(|g| g.get().running);
        if running != Some(false) {
            return "game";
        }
        if self.c.mon.is_none() || self.c.mon_missing {
            return "screen";
        }
        if self.page().exclusive() || (self.c.page == PageId::Cal && self.pages.cal.dirty()) {
            return "setup";
        }
        ""
    }

    fn update_mirror(&mut self) {
        if self.c.mirror.is_none() || !self.started {
            return;
        }
        let blocked = if !self.c.mirroring {
            self.mirror_blocked()
        } else if self.c.game_watch.as_ref().and_then(|g| g.get().running) != Some(false) {
            "game"
        } else if self.c.mon.is_none() || self.c.mon_missing {
            "screen"
        } else {
            ""
        };
        let mirror = self.c.mirror.as_ref().unwrap();
        mirror.set_blocked(blocked);
        let showing = mirror.showing();
        if showing && !self.c.mirroring {
            log::info!("showing the editor's preview: buttons go to the editor, and nothing is sent to the game");
            let p = self.c.page;
            self.pages.get(p).on_leave(&mut self.c);
            self.c.popup = None;
            self.mirror_view = None;
            self.c.mirroring = true;
        } else if self.c.mirroring && !showing {
            log::info!("stopped showing the editor's preview");
            self.c.mirroring = false;
            self.mirror_no = None;
            self.mirror_image = None;
            let p = self.c.page;
            self.pages.get(p).on_enter(&mut self.c);
        }
        let now = util::mono();
        if self.c.power.showing != self.c.mirroring {
            let m = self.c.mirroring;
            self.c.power.show(m, now);
        }
        if self.c.mirroring && Some((self.c.glow, self.c.brt)) != self.mirror_view {
            self.mirror_view = Some((self.c.glow, self.c.brt));
            self.c.mirror.as_ref().unwrap().view(self.c.glow, self.c.brt);
        }
    }

    /// Turned off on the MFD or in the tray menu.
    fn stop_mirror(&mut self) {
        if self.c.mirroring {
            if let Some(m) = &self.c.mirror {
                m.stop_showing();
            }
            self.update_mirror();
        }
    }

    /// The editor's picture, with any popup from the knob or CONT on top.
    fn mirror_page(&mut self, s: i32) -> Surface {
        if let Some((no, size, pixels)) = self.c.mirror.as_ref().and_then(|m| m.picture()) {
            if Some(no) != self.mirror_no {
                self.mirror_no = Some(no);
                let size = size as i32;
                let mut img = Surface::new(size, size);
                for (i, px) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    img.px[i] = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
                }
                self.mirror_image = Some(if size == s { img } else { img.smoothscale(s, s) });
            }
        }
        self.c.paint.scale.set(s as f64 / BASE);
        let mut sym = Surface::new(s, s);
        if let Some(img) = self.mirror_image.as_ref().filter(|i| i.w == s) {
            sym.blit(img, 0, 0, Blend::Copy);
        }
        draw_popup(&self.c, self.page(), &mut sym, s);
        sym
    }

    /// Is Star Citizen running and past its splash and loading screens? None = can't tell.
    fn game_ready(&mut self) -> Option<bool> {
        let watch = self.c.game_watch.as_ref()?.get();
        if watch.running != Some(true) {
            self.c.ready_session = None;
            return watch.running;
        }
        if self.c.ready_session == Some(watch.session) {
            return Some(true);
        }
        let why = if self.c.gamelog.is_none() {
            Some("Game.log is switched off, so there's no way to see its menu".to_string())
        } else if self.c.tel().live {
            Some("it's sending telemetry".to_string())
        } else {
            let gl = self.c.gl_state().unwrap_or_default();
            reached_menu(util::now(), watch.started_at, watch.seen_at, &gl)
        };
        let why = why?;
        if why.is_empty() {
            return Some(false);
        }
        self.c.ready_session = Some(watch.session);
        log::info!("Star Citizen is ready: {why}");
        Some(true)
    }

    /// Short explanation for the tray icon.
    fn status(&self) -> String {
        let c = &self.c;
        if c.hardware && (c.mon.is_none() || c.mon_missing) {
            return "Waiting for the MFD's screen".into();
        }
        if let Some(w) = c.game_watch.as_ref().map(|g| g.get()) {
            if c.power.auto && !c.power.on && w.running == Some(true) && c.ready_session != Some(w.session) {
                return "Off: waiting for Star Citizen's menu".into();
            }
        }
        c.power.describe(util::mono())
    }

    fn stop_animation(&mut self, why: &str) {
        if self.c.crt.active() {
            log::info!("startup animation stopped: {why}");
            self.c.crt.stop();
        }
        if self.c.crt_off.active() {
            log::info!("power-off animation stopped: {why}");
            self.c.crt_off.stop();
        }
    }

    /// Something on the screen is moving, so it's drawn more often.
    fn animating(&self) -> bool {
        self.c.crt.active() || self.c.crt_off.active() || self.c.crt_down.active() || effects::moving(&self.c)
    }

    /// Play the startup animation, waiting for the MFD screen to light up first if it was off.
    fn play_startup(&mut self, why: &str) {
        let waking = self.c.mfd_screen.as_ref().map(|s| !s.lit()).unwrap_or(false);
        let delay = seconds(&self.c.cfg["startup_animation"]["wake_delay_s"], 1.5, 10.0);
        self.c.crt.start(if waking { delay } else { 0.0 });
        log::info!("startup animation ({why}){}", if waking { ", waiting for the screen to light up" } else { "" });
    }

    /// Send the screen and light settings again: after a replug or sleep, they may have been forgotten.
    fn refresh_devices(&mut self) {
        if let Some(s) = &self.c.mfd_screen {
            s.refresh();
        }
        if let Some(l) = &self.c.mfd_lights {
            l.refresh();
        }
        self.plan_off_again();
    }

    fn plan_off_again(&mut self) {
        self.c.off_again = OFF_AGAIN_S.iter().map(|s| self.c.t + s).collect();
    }

    fn send_off_again(&mut self) {
        if self.c.off_again.first().map(|t| self.c.t >= *t).unwrap_or(false) {
            self.c.off_again.remove(0);
            if self.c.mfd_was_on == Some(false) {
                if let Some(s) = &self.c.mfd_screen {
                    s.refresh();
                }
            }
        }
    }

    /// A button was pressed. True = it only turned the MFD on.
    fn wake(&mut self, act: Option<&str>) -> bool {
        if !self.c.power.button(util::mono()) {
            return false;
        }
        let act = act.unwrap_or("");
        !HELD_ACTIONS.contains(&act) || self.given_a_job(act)
    }

    fn tray_menu(&self) -> Vec<Item> {
        vec![
            Item::disabled(self.status()),
            Item::separator(),
            Item::new("Open the editor (panels and settings)", "editor"),
            Item::separator(),
            Item::new(
                format!("Turn screen and button lights {}", if self.c.power.on { "off" } else { "on" }),
                "toggle",
            )
            .bold(),
            Item::separator(),
            self.version_item(),
            Item::new("Restart the MFD app", "restart"),
            Item::new("Exit", "exit"),
        ]
    }

    fn version_item(&self) -> Item {
        let v = env!("CARGO_PKG_VERSION");
        if release::REPO.is_none() {
            return Item::disabled(format!("Version {v}"));
        }
        let st = self.c.releases.st.0.lock().unwrap();
        if let Some(n) = &st.newer {
            return Item::new(format!("Update available: version {n} (open the download page)"), "download");
        }
        if st.checking {
            return Item::disabled("Checking for updates\u{2026}");
        }
        if st.error.is_some() {
            return Item::new("Update check failed: check now", "check-update");
        }
        if st.checked.is_some() {
            return Item::new(format!("Version {v} is up to date: check now"), "check-update");
        }
        Item::new(format!("Check for updates (version {v})"), "check-update")
    }

    /// MENU's EDITOR button: the same as the tray menu's.
    fn open_editor(&mut self) {
        self.on_tray("editor");
        self.c.popup_text("OPENING THE EDITOR\nON YOUR PC", 2.5);
    }

    /// [(level, label), ...]: the screen's own brightness steps.
    fn backlight_steps(&self) -> Vec<(u32, String)> {
        let Some(screen) = &self.c.mfd_screen else { return vec![] };
        let st = screen.st.lock().unwrap();
        let top = st.backlight_max.unwrap_or(0);
        if top == 0 {
            return vec![];
        }
        if top <= 12 {
            return (1..=top)
                .map(|v| {
                    (
                        v,
                        if v == 1 {
                            format!("{v} (dimmest)")
                        } else if v == top {
                            format!("{v} (brightest)")
                        } else {
                            v.to_string()
                        },
                    )
                })
                .collect();
        }
        let mut steps: BTreeMap<u32, String> = (1..=10)
            .map(|i| ((util::pyround(top as f64 * i as f64 / 10.0) as u32).max(1), format!("{}%", i * 10)))
            .collect();
        let now = self.c.backlight.or(st.backlight);
        if let Some(n) = now.filter(|n| (1..=top).contains(n) && !steps.contains_key(n)) {
            steps.insert(n, format!("{}%", util::pyround(n as f64 * 100.0 / top as f64)));
        }
        steps.into_iter().collect()
    }

    /// What the editor's Settings tab shows: your settings, and what can be checked about your setup.
    pub fn settings_state(&self) -> Json {
        let c = &self.c;
        let rules = &c.power;
        let choices = |list: &[i64], have: i64| {
            let mut v: Vec<i64> = list.to_vec();
            if !v.contains(&have) {
                v.push(have);
            }
            v.sort();
            v
        };
        let rs = c.releases.st.0.lock().unwrap();
        let ships = c.ship_list.ships.read().unwrap();
        let pairs = |l: &[(&str, &str)]| -> Json { l.iter().map(|(a, b)| json!([a, b])).collect() };
        let mut out = json!({
            "auto": rules.auto, "off_after": rules.off_after_min as i64, "wake": rules.wake_min as i64,
            "power_down": rules.down_on_close,
            "off_after_choices": choices(&OFF_AFTER_CHOICES, rules.off_after_min as i64),
            "wake_choices": choices(&WAKE_CHOICES, rules.wake_min as i64),
            "backlight": c.mfd_screen.as_ref().and_then(|s| c.backlight.or(s.st.lock().unwrap().backlight)),
            "backlight_levels": self.backlight_steps().into_iter().map(|(v, l)| json!([v, l])).collect::<Vec<_>>(),
            "lights": c.lights, "lights_choices": choices(&LIGHT_CHOICES, c.lights),
            "clock": c.clock_style(), "clocks": pairs(&CLOCKS),
            "flash": c.alert_flash, "flash_choices": [0, 25, 50, 75, 100],
            "alert_hit": c.alert_styles.hit, "alert_hit_choices": pairs(&alerts::HIT),
            "alert_missile": c.alert_styles.missile, "alert_missile_choices": pairs(&alerts::MISSILE),
            "animation": c.cfg["startup_animation"]["enabled"] != json!(false),
            "signal_lost": c.cfg["eject"]["signal_lost"] != json!(false),
            "effects": effects::NAMES.iter().map(|n| (n.to_string(), json!(effects::on(c, n)))).collect::<serde_json::Map<_, _>>(),
            "link_style": effects::link_style(c), "link_styles": pairs(&effects::LINK_STYLES),
            "auto_panels": c.cfg["auto_panels"]["enabled"] != json!(false),
            "ship_colors": c.cfg["ship_colors"]["enabled"] == json!(true),
            "hangar": Json::Null,
            "ships": {"use": *c.ship_list.use_.lock().unwrap(), "update": *c.ship_list.update.lock().unwrap(), "count": ships.len(),
                      "made": ships.made, "game": ships.game},
            "sound": c.sounds.style, "sounds": pairs(&sounds::STYLES), "volume": c.sounds.volume,
            "volumes": sounds::VOLUMES, "sound_problem": !c.sounds.problem.is_empty(),
            "startup": c.starts_with_windows.load(Ordering::SeqCst),
            "version": {"have": env!("CARGO_PKG_VERSION"), "newer": rs.newer, "check": rs.check && release::REPO.is_some(), "checking": rs.checking,
                        "checked": rs.checked.is_some(), "problem": rs.error.is_some()},
        });
        if let Some(h) = &c.hangar {
            let mut hs = h.status();
            hs["update"] = json!(c.cfg["hangar"]["update"] != json!(false));
            out["hangar"] = hs;
        }
        if let (Some(o), Some(setup)) = (out.as_object_mut(), c.setup_state().as_object()) {
            for (k, v) in setup {
                o.insert(k.clone(), v.clone());
            }
        }
        if let (Some(o), Some(d)) = (out.as_object_mut(), &self.desk) {
            o.insert("desk".into(), d.state(c));
        }
        out
    }

    /// The editor's Settings tab: use what's been chosen there, and tell it how things are now.
    fn update_settings(&mut self) {
        let Some(mirror) = &self.c.mirror else { return };
        let commands = mirror.commands();
        for command in commands {
            if !mirror::usable(&command) {
                log::warn!("the editor asked for something the Settings tab can't change");
                continue;
            }
            self.on_tray(&command);
            self.c.next_tray = 0.0;
        }
        let now = util::mono();
        let (connected, found) = match &self.c.mirror {
            Some(m) => (m.connected(), m.found()),
            None => return,
        };
        if !connected || now - self.c.settings_at < SETTINGS_EVERY_S {
            return;
        }
        self.c.settings_at = now;
        let state = self.settings_state();
        if Some(&state) != self.c.settings_sent.as_ref()
            || found != self.c.settings_found
            || now - self.c.settings_sent_at >= SETTINGS_RESEND_S
        {
            self.c.mirror.as_ref().unwrap().settings(state.clone());
            self.c.settings_sent = Some(state);
            self.c.settings_found = found;
            self.c.settings_sent_at = now;
        }
    }

    /// Read Game.log from this file, or from a folder with Game.log in it ("" = find it by itself).
    fn use_gamelog(&mut self, path: &str) {
        let mut path = path.trim().trim_matches('"').trim().to_string();
        if !path.is_empty() {
            let mut p = std::path::PathBuf::from(&path);
            if p.is_dir() && p.join("Game.log").is_file() {
                p = p.join("Game.log");
            }
            let usable =
                p.is_absolute() && p.extension().map(|e| e.eq_ignore_ascii_case("log")).unwrap_or(false) && p.is_file();
            if !usable {
                self.c.gamelog_problem =
                    "That isn't a log file that's there. It's usually Game.log, in the game's LIVE folder.".into();
                return;
            }
            path = p.to_string_lossy().into_owned();
        }
        self.c.gamelog_problem.clear();
        self.c.cfg["gamelog"]["path"] = json!(path);
        self.c.cfg["gamelog"]["enabled"] = json!(true);
        self.c.save_config();
        match &self.c.gamelog {
            None => {
                let g = GameLog::new(&path);
                g.start();
                self.c.gamelog = Some(g);
            }
            Some(g) => g.use_path(&path),
        }
        log::info!("Game.log: {}", if path.is_empty() { "found by itself" } else { "chosen in the editor" });
    }

    fn wake_to_show(&mut self, now: f64) {
        if !self.c.power.on && !self.c.power.button(now) {
            self.c.power.set(true, now);
        }
    }

    pub fn on_tray(&mut self, command: &str) {
        let (name, value) = command.split_once(':').unwrap_or((command, ""));
        let now = util::mono();
        let save = |c: &Core| {
            c.save_config();
        };
        match name {
            "editor" => start_program(&["--editor"]),
            "toggle" => {
                self.stop_mirror();
                self.c.power.toggle(now);
            }
            "auto" => {
                let a = on_off(value, self.c.power.auto);
                self.c.power.set_auto(a, now);
                self.save_power();
            }
            "power-down" if value == "on" || value == "off" => {
                self.c.power.down_on_close = value == "on";
                self.save_power();
            }
            "off_after" if number(value, 1, 1440).is_some() => {
                self.c.power.set_times(now, Some(number(value, 1, 1440).unwrap() as f64), None);
                self.save_power();
            }
            "wake" if number(value, 1, 1440).is_some() => {
                self.c.power.set_times(now, None, Some(number(value, 1, 1440).unwrap() as f64));
                self.save_power();
            }
            "backlight" => {
                if let Some(v) =
                    number(value, 1, 100000).filter(|v| self.backlight_steps().iter().any(|(l, _)| *l as i64 == *v))
                {
                    self.c.backlight = Some(v as u32);
                    self.c.mark_dirty();
                }
            }
            "lights" if number(value, 0, 100).is_some() => {
                self.c.lights = number(value, 0, 100).unwrap();
                self.c.lights_shown_until = self.c.t + LIGHTS_SHOWN_S;
                self.c.mark_dirty();
            }
            "flash" => {
                let flash = number(value, 0, 100).unwrap_or(-1);
                if flash == 0 || FLASH_CHOICES.contains(&flash) {
                    self.c.alert_flash = flash;
                    self.c.cfg["alert_lights"]["flash"] = json!(flash);
                    save(&self.c);
                    if flash != 0 {
                        self.c.flash_preview_at = self.c.t;
                    }
                }
            }
            "alert-hit" | "alert-missile" if alerts::is_style(&name[6..], value) => {
                let kind = &name[6..];
                if kind == "hit" {
                    self.c.alert_styles.hit = value.to_string();
                } else {
                    self.c.alert_styles.missile = value.to_string();
                }
                self.c.cfg["alerts"] = self.c.alert_styles.to_json();
                save(&self.c);
                self.wake_to_show(now);
                self.c.preview_alert(kind);
            }
            "alert-test" if value == "hit" || value == "missile" => {
                self.wake_to_show(now);
                self.c.preview_alert(value);
            }
            "animation" => {
                let was = self.c.cfg["startup_animation"]["enabled"] != json!(false);
                self.c.cfg["startup_animation"]["enabled"] = json!(on_off(value, was));
                save(&self.c);
            }
            "signal-lost" if value == "on" || value == "off" => {
                self.c.cfg["eject"]["signal_lost"] = json!(value == "on");
                save(&self.c);
            }
            "auto-panels" if value == "on" || value == "off" => {
                self.c.cfg["auto_panels"]["enabled"] = json!(value == "on");
                save(&self.c);
            }
            "ship-colors" if value == "on" || value == "off" => {
                self.c.cfg["ship_colors"]["enabled"] = json!(value == "on");
                save(&self.c);
            }
            "ships" | "ships-update" if value == "on" || value == "off" => {
                let which = if name == "ships" { "enabled" } else { "update" };
                if !self.c.cfg["ships"].is_object() {
                    self.c.cfg["ships"] = json!({});
                }
                self.c.cfg["ships"][which] = json!(value == "on");
                save(&self.c);
                if name == "ships" {
                    self.c.ship_list.choose(Some(value == "on"), None);
                } else {
                    self.c.ship_list.choose(None, Some(value == "on"));
                }
                self.c.tel.forget_names();
            }
            "update-check" if value == "on" || value == "off" => {
                if !self.c.cfg["updates"].is_object() {
                    self.c.cfg["updates"] = json!({});
                }
                self.c.cfg["updates"]["check"] = json!(value == "on");
                save(&self.c);
                self.c.releases.choose(value == "on");
            }
            "hangar-update" if value == "on" || value == "off" => {
                self.c.cfg["hangar"]["update"] = json!(value == "on");
                save(&self.c);
                if self.c.args.snapshot.is_none() {
                    if let Some(h) = &self.c.hangar {
                        h.choose(value == "on");
                    }
                }
            }
            "check-update" => self.c.releases.check_now(),
            "download" => util::open_url(&release::page()),
            "mcdu" | "ufc" | "ecam" | "fcu" => {
                let ok = match self.desk.as_mut() {
                    Some(d) => d.command(&mut self.c, name, value),
                    None => false,
                };
                if !ok {
                    log::warn!("the {name} setting {value:?} isn't one it has");
                }
            }
            "clock" if CLOCKS.iter().any(|(k, _)| *k == value) => {
                self.c.cfg["display"]["clock"] = json!(value);
                save(&self.c);
            }
            "link-style" if effects::LINK_STYLES.iter().any(|(k, _)| *k == value) => {
                if !self.c.cfg["effects"].is_object() {
                    self.c.cfg["effects"] = json!({});
                }
                self.c.cfg["effects"]["link_style"] = json!(value);
                save(&self.c);
                effects::demo(&mut self.c);
            }
            "link-demo" => effects::demo(&mut self.c),
            "effect" => {
                let (which, on) = value.split_once(':').unwrap_or((value, ""));
                if effects::NAMES.contains(&which) && (on == "on" || on == "off") {
                    if !self.c.cfg["effects"].is_object() {
                        self.c.cfg["effects"] = json!({});
                    }
                    self.c.cfg["effects"][which] = json!(on == "on");
                    save(&self.c);
                }
            }
            "play-animation" => {
                self.wake_to_show(now);
                self.play_startup("play it now");
            }
            "sound-test" if sounds::KINDS.contains(&value) => self.c.sounds.play(value),
            "sound" | "sound-volume" => {
                if name == "sound" {
                    self.c.sounds.set(Some(value), None);
                } else {
                    self.c.sounds.set(None, number(value, 0, 1000));
                }
                self.c.cfg["sounds"]["style"] = json!(self.c.sounds.style);
                self.c.cfg["sounds"]["volume"] = json!(self.c.sounds.volume);
                save(&self.c);
                self.c.sounds.play("press");
            }
            "startup" if ["", "on", "off"].contains(&value) => {
                let want = match value {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                };
                let flag = self.c.starts_with_windows.clone();
                std::thread::Builder::new()
                    .name("startup".into())
                    .spawn(move || {
                        let on = startup::is_on();
                        if want.map(|w| w != on).unwrap_or(true) {
                            if on {
                                startup::turn_off();
                            } else {
                                startup::turn_on();
                            }
                        }
                        flag.store(startup::is_on(), Ordering::SeqCst);
                    })
                    .ok();
            }
            "gamelog" => self.use_gamelog(value),
            "restart" => start_program(&["--replace"]),
            "resume" => {
                log::info!("the PC woke up");
                self.refresh_devices();
            }
            "display-change" => {
                log::info!("Windows changed its display settings");
                self.plan_off_again();
            }
            "exit" => self.quit(),
            "session-end" => {
                log::info!("Windows is shutting down or signing out");
                self.c.restore_on_exit = false;
                self.quit();
            }
            _ => {}
        }
    }

    fn save_power(&mut self) {
        let r = &self.c.power;
        let v = json!({"auto": r.auto, "off_after_min": r.off_after_min as i64, "wake_min": r.wake_min as i64, "down_on_close": r.down_on_close});
        for (k, val) in v.as_object().unwrap() {
            self.c.cfg["power"][k] = val.clone();
        }
        self.c.save_config();
    }

    pub fn set_profile(&mut self, n: u8, quiet: bool) {
        if !(1..=3).contains(&n) || n == self.c.profile {
            return;
        }
        self.c.profile = n;
        let pos = n.to_string();
        if self.c.book.is_some() {
            let mut id = self.c.book.as_mut().unwrap().go(&pos);
            self.c.by_hand = None;
            if let Some(want) = self.auto_want(&pos) {
                self.c.book.as_mut().unwrap().choose(&pos, &want);
                id = want;
            }
            if self.page().exclusive() {
                self.load_panel(&id);
            } else {
                self.show_panel(&id, quiet);
            }
            self.c.mark_dirty();
            return;
        }
        if !self.page().exclusive() {
            self.go_home();
        }
        if !quiet {
            let name = self.c.profile_cfg(n)["name"].as_str().unwrap_or("").to_string();
            self.c.popup_text(&format!("PROFILE {n} · {name}"), 1.5);
        }
        self.c.mark_dirty();
    }

    /// Levels a UFC or HUD knob set for every MFD (only MFD 1 runs those panels): (job, 0 to 1).
    pub fn take_mfd_levels(&mut self) -> Vec<(String, f64)> {
        self.desk.as_mut().map(|d| std::mem::take(&mut d.mfd_levels)).unwrap_or_default()
    }

    /// A knob on another panel set this MFD's screen brightness or button lights. All the way down is off.
    pub fn set_mfd_level(&mut self, job: &str, at: f64) {
        self.last_input = self.c.t;
        match job {
            "mfd_screens" => {
                self.c.brt = if at < 0.02 { 0.0 } else { at.clamp(0.05, 1.0) };
                self.popup_brt();
            }
            "mfd_lights" => {
                self.c.lights = (at * 100.0).round().clamp(0.0, 100.0) as i64;
                self.c.lights_shown_until = self.c.t + LIGHTS_SHOWN_S;
                self.c.popup = Some((Popup::Lights, self.c.t + 1.5));
            }
            _ => return,
        }
        if !self.c.power.on && at >= 0.02 {
            self.c.power.set(true, util::mono());
        }
        self.c.mark_dirty();
    }

    fn popup_brt(&mut self) {
        if self.c.cfg["brightness"]["popup"] != json!(false) {
            self.c.popup = Some((Popup::Brt, self.c.t + 1.5));
        }
    }

    /// CONT rocker: phosphor glow from crisp (0) to soft.
    fn step_glow(&mut self, d: f64) {
        self.c.glow = ((self.c.glow + GLOW_STEP * d).clamp(0.0, GLOW_MAX) * 100.0).round() / 100.0;
        self.c.popup = Some((Popup::Cont, self.c.t + 1.5));
        self.c.mark_dirty();
    }

    // ---- navigation ----

    pub fn goto(&mut self, id: PageId, remember: bool) {
        if id == PageId::Ship {
            if let Some(b) = &self.c.book {
                let at = b.at(&self.c.profile.to_string());
                self.load_panel(&at);
            }
        }
        let old = self.c.page;
        if self.started && id != old {
            self.pages.get(old).on_leave(&mut self.c);
            if !self.pages.at(old).transient() {
                self.c.prev_page = Some(old);
            }
        }
        self.c.page = id;
        if remember && !self.pages.at(id).transient() {
            self.c.profile_pages.insert(self.c.profile, id.name().to_string());
            self.c.mark_dirty();
        }
        self.pages.get(id).on_enter(&mut self.c);
    }

    /// Run what the pages asked for.
    pub fn process(&mut self) {
        for _ in 0..16 {
            if self.c.req.is_empty() {
                break;
            }
            let reqs: Vec<Req> = std::mem::take(&mut self.c.req);
            for r in reqs {
                match r {
                    Req::Goto(p) => self.goto(p, true),
                    Req::OpenPanel(id) => self.open_panel(&id),
                    Req::PutHere(id) => self.put_here(&id),
                    Req::OpenEditor => self.open_editor(),
                    Req::Quit => self.quit(),
                    Req::FinishMapping => {
                        // the MFD may have other buttons than the panel was laid out for
                        if let Some(panel) = self.c.panel_used.clone() {
                            self.use_panel(&panel);
                        }
                        self.go_home();
                        self.sync_held();
                    }
                    Req::CancelMapping => {
                        self.goto(PageId::Menu, true);
                        self.c.popup_text("MAPPING CANCELLED\nOLD MAPPING KEPT", 2.5);
                        self.sync_held();
                    }
                }
            }
        }
        self.c.page_prompting = self.page().prompting(&self.c);
    }

    fn press_inner(&mut self, i: u32) {
        if self.too_soon() {
            return;
        }
        self.c.inner_flash = (i, self.c.t);
        let p = self.c.page;
        self.pages.get(p).on_inner(&mut self.c, i);
    }

    /// The panel has only just appeared, so this press was probably meant for the last one.
    fn too_soon(&self) -> bool {
        self.c.page == PageId::Ship && self.c.t < self.c.panel_guard
    }

    fn update_alerts(&mut self) {
        let c = &mut self.c;
        let (hit, incoming) = {
            let d = c.tel.data();
            (d.live && lit(d.annun.get("HIT")), d.live && lit(d.annun.get("MISL")))
        };
        let l = hit || c.t < c.hit_test_until;
        if l && c.alert_styles.hit == "blink" {
            c.hit_until = c.t + HIT_HOLD_S;
        } else if l && (!c.hit_lit || c.t - c.hit_at >= alerts::PULSE_S) {
            c.hit_pulse();
        }
        c.hit_lit = l;
        let misl = incoming || c.t < c.misl_preview_until;
        if !misl {
            c.misl_ignored = false;
        }
        c.misl_alert = misl && !c.misl_ignored;
    }

    /// REFUEL COMPLETE from Game.log.
    fn update_news(&mut self) {
        let Some(done) = self.c.gamelog.as_ref().and_then(|g| g.refuelled_at()) else { return };
        if Some(done) != self.c.refuel_seen {
            self.c.refuel_seen = Some(done);
            if util::now() - done < REFUEL_NEWS_S {
                log::info!("Landing Services finished refuelling");
                self.c.popup_text("REFUEL COMPLETE", REFUEL_POPUP_S);
            }
        }
    }

    fn press_osb(&mut self, n: u32) {
        let page = self.page();
        let menu = n == 18 && page.menu_button() && !page.labels(&self.c).contains_key(&18);
        if !menu && self.too_soon() {
            return;
        }
        self.c.osb_flash = (n, self.c.t);
        if menu && misl_button(&self.c, self.page()) {
            self.c.misl_ignored = true;
            self.c.misl_preview_until = -1.0;
        } else if menu {
            self.goto(PageId::Menu, true);
        } else {
            let p = self.c.page;
            self.pages.get(p).on_osb(&mut self.c, n);
        }
    }

    pub fn quit(&mut self) {
        self.c.running = false;
    }

    // ---- input ----

    /// Something from the MFD.
    pub fn on_input(&mut self, e: &HwEvent) {
        let sound = match e {
            HwEvent::Button(b, true) => {
                !self.page().exclusive()
                    && self
                        .c
                        .hw
                        .button_action(*b)
                        .map(|a| a.starts_with("osb") || a.starts_with("inner"))
                        .unwrap_or(false)
            }
            _ => false,
        };
        self.c.sound_result = None;
        if matches!(e, HwEvent::Button(_, true)) {
            if self.c.t < self.c.signal_lost_until {
                self.c.signal_lost_until = -1.0;
            }
            effects::skip(&mut self.c);
        }
        self.handle_input(e);
        self.process();
        if sound {
            let kind = self.c.sound_result.unwrap_or("press");
            self.c.sounds.play(kind);
        }
    }

    fn update_eject(&mut self) {
        let Some(w) = &mut self.c.eject_watch else { return };
        let tel = self.c.tel.data();
        let since = self.c.t - w.at;
        let seen = if tel.live {
            (tel.ship.clone(), tel.locomotion.clone().unwrap_or_default())
        } else {
            (None, "no telemetry".to_string())
        };
        if seen != w.seen {
            log::info!(
                "eject +{since:.2} s: ship {:?} -> {:?}, locomotion {} -> {}",
                w.seen.0,
                seen.0,
                w.seen.1,
                seen.1
            );
            w.seen = seen;
        }
        let events = self.c.game_tlm.as_ref().map(|g| g.events()).unwrap_or_default();
        for (when, name) in events {
            let key = ((when * 1000.0) as u64, name.clone());
            if when >= w.epoch && !w.events.contains(&key) {
                w.events.insert(key);
                log::info!("eject +{:.2} s: event {name}", when - w.epoch);
            }
        }
        let mut left = tel.live
            && tel.locomotion.is_some()
            && (tel.locomotion.as_deref() != Some("SEATED")
                || tel.ship.as_ref().map(|s| *s != w.ship).unwrap_or(false));
        left = left || w.events.iter().any(|(_, n)| n == "ACTOR_LEAVE_SEAT");
        if left {
            log::info!("eject: the game says you've left {}, after {since:.2} s", w.ship);
            self.c.eject_watch = None;
            self.signal_lost();
        } else if since > EJECT_WATCH_S {
            log::info!("eject: still in {} after {EJECT_WATCH_S:.0} s, so no SIGNAL LOST (this ship may not have an ejection seat)", w.ship);
            self.c.eject_watch = None;
        }
    }

    fn signal_lost(&mut self) {
        if self.c.cfg["eject"]["signal_lost"] != json!(false) {
            self.c.signal_lost_until = self.c.t + SIGNAL_LOST_S;
            log::info!("ejected: SIGNAL LOST");
        }
    }

    fn handle_input(&mut self, e: &HwEvent) {
        match e {
            HwEvent::Connected | HwEvent::Disconnected => {
                self.c.held.clear();
                if *e == HwEvent::Connected {
                    self.fit_mfd();
                    if let Some(l) = &self.c.mfd_lights {
                        l.refresh();
                    }
                }
            }
            HwEvent::Button(b, down) => {
                let act = self.c.hw.button_action(*b);
                if *down && !matches!(act.as_deref(), Some("brt_up") | Some("brt_down")) {
                    let why = format!("skipped by {}", act.clone().unwrap_or_else(|| format!("button {}", b + 1)));
                    self.stop_animation(&why);
                }
                if let Some(a) = &act {
                    if *down {
                        self.c.held.insert(a.clone());
                    } else {
                        self.c.held.remove(a);
                    }
                }
                if *down && (act.as_deref() != Some("brt_push") || self.page().exclusive()) && self.wake(act.as_deref())
                {
                    return;
                }
            }
            _ => {}
        }
        if *e == HwEvent::Connected {
            if let Some(m) = &self.c.hw.mfd {
                log::info!("MFD connected: {:?} {:04X}:{:04X}", m.name, m.vid, m.pid);
                let held: Vec<usize> = self.c.hw.held_buttons().iter().map(|b| b + 1).collect();
                let axes: Vec<f64> = (0..m.axes).map(|a| (self.c.hw.axis(a) * 1000.0).round() / 1000.0).collect();
                log::info!("  buttons held now: {held:?}  axes: {axes:?}");
            }
            self.c.popup_text("MFD CONNECTED", 1.5);
            if !util::truthy(&self.c.cfg["controls"]["mapped"]) && !self.c.map_autostarted {
                self.c.map_autostarted = true;
                self.goto(PageId::Map, true);
            } else {
                self.sync_held();
            }
            return;
        }
        if *e == HwEvent::Disconnected {
            self.c.popup_text("MFD DISCONNECTED", 1.5);
            if self.c.page == PageId::Map && !self.pages.map.done() {
                self.go_home();
            }
            return;
        }
        if self.c.mirroring {
            if let HwEvent::Button(b, down) = e {
                let act = self.c.hw.button_action(*b);
                let m = self.c.mirror.as_ref().unwrap();
                match act.as_deref() {
                    Some(a) if a.starts_with("osb") => m.button(&a[3..], *down),
                    Some(a) if a.starts_with("inner") => m.button(&format!("i{}", &a[5..]), *down),
                    Some(a @ ("sym_up" | "sym_down")) if self.c.book.is_some() => {
                        if *down {
                            m.step(if a == "sym_up" { -1 } else { 1 });
                        }
                    }
                    Some(a) => {
                        let before = self.c.profile;
                        self.do_action(a, *down, true);
                        if self.c.profile != before {
                            if let Some(m) = &self.c.mirror {
                                m.position(self.c.profile);
                            }
                        }
                    }
                    None => {}
                }
                return;
            }
        }
        let p = self.c.page;
        if self.page().raw_input() {
            self.pages.get(p).on_raw(&mut self.c, e);
        }
        if self.page().exclusive() || self.c.page != p {
            return;
        }
        match e {
            HwEvent::Button(b, down) => {
                if let Some(act) = self.c.hw.button_action(*b) {
                    self.do_action(&act, *down, false);
                }
            }
            HwEvent::Axis(a, v) => match self.c.hw.axis_mapping(*a) {
                Some(m) if m["action"] == json!("brightness") => self.set_brt_axis(*v, &m, false),
                Some(m) if m["action"] == json!("lights") => self.set_lights_axis(*v, &m, false),
                _ => {}
            },
            _ => {}
        }
    }

    /// The MFD that's plugged in may be another model than last time: its own buttons, unless you've mapped them.
    fn fit_mfd(&mut self) {
        let Some(model) = self.c.hw.mfd.as_ref().and_then(|m| m.model()) else { return };
        if !config::fit_buttons(&mut self.c.cfg, model) {
            return;
        }
        log::info!("  this MFD's own buttons are used ({model:?})");
        self.c.save_config();
        self.c.hw.use_cfg(&self.c.cfg);
        // the panel goes on the buttons this one has
        if let Some(panel) = self.c.panel_used.clone() {
            self.use_panel(&panel);
        }
    }

    /// What one of the MFD's other controls does instead of its usual job, if you've given it one in the editor.
    fn own_job(&self, act: &str) -> Option<Json> {
        if self.c.mirroring || self.c.page != PageId::Ship {
            return None;
        }
        self.c.book.as_ref()?.control(act)
    }

    /// Have you given this control another job? Its usual one is then never done.
    fn given_a_job(&self, act: &str) -> bool {
        self.c.book.as_ref().is_some_and(|b| b.control(act).is_some())
    }

    fn do_own_job(&mut self, act: &str, job: &Json) {
        match job["does"].as_str().unwrap_or("") {
            "keys" => {
                if !self.too_soon() {
                    let name = job["name"].as_str().filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| {
                        panel::CONTROLS.iter().find(|c| c.0 == act).map(|c| c.1.to_uppercase()).unwrap_or_default()
                    });
                    let keys = job["keys"].as_str().unwrap_or("").to_string();
                    self.pages.ship.send_own(&mut self.c, &keys, &name);
                }
            }
            "panel_next" => self.step_panel(1),
            "panel_prev" => self.step_panel(-1),
            "open" => {
                let id = job["panel"].as_str().unwrap_or("").to_string();
                self.open_panel(&id);
            }
            "stopwatch" => self.pages.ship.toggle_stopwatch(&mut self.c),
            _ => {}
        }
    }

    pub fn do_action(&mut self, act: &str, down: bool, quiet: bool) {
        if let Some(job) = self.own_job(act) {
            if down {
                self.do_own_job(act, &job);
            }
            return;
        }
        if let Some(n) = act.strip_prefix("osb") {
            if down {
                if let Ok(n) = n.parse() {
                    self.press_osb(n);
                }
            } else {
                let p = self.c.page;
                self.pages.get(p).on_release(&mut self.c);
            }
        } else if let Some(i) = act.strip_prefix("inner") {
            if down {
                if let Ok(i) = i.parse() {
                    self.press_inner(i);
                }
            } else {
                let p = self.c.page;
                self.pages.get(p).on_release(&mut self.c);
            }
        } else if act == "brt_up" || act == "brt_down" {
            if down {
                self.knob_turn(if act == "brt_up" { 1 } else { -1 });
            }
        } else if act == "power_off" {
            self.c.off_switch = down;
        } else if act == "brt_push" {
            if down && (self.c.hardware || !self.page().force_on()) {
                self.stop_mirror();
                self.c.power.toggle(util::mono());
            }
        } else if act == "mode_day" || act == "mode_ngt" {
            if down {
                let night = act == "mode_ngt";
                if night != self.c.night {
                    self.c.night = night;
                    self.c.mark_dirty();
                }
                if !quiet {
                    self.c.popup_text(if night { "NIGHT" } else { "DAY" }, 1.0);
                }
            }
        } else if act == "profile_next" || act == "profile_prev" {
            // an MFD without the position switch goes round the three positions with one of its own controls
            if down {
                let by = if act == "profile_next" { 0 } else { 1 };
                self.set_profile((self.c.profile + by) % 3 + 1, quiet);
            }
        } else if let Some(n) = act.strip_prefix("profile_") {
            if down {
                if let Ok(n) = n.parse() {
                    self.set_profile(n, quiet);
                }
            } else if !self.c.hw.mapped_actions().contains("profile_2")
                && !(self.c.hw.action_held("profile_1") || self.c.hw.action_held("profile_3"))
            {
                self.set_profile(2, quiet);
            }
        } else if act == "cont_up" || act == "cont_down" {
            if down {
                self.step_glow(if act == "cont_up" { 1.0 } else { -1.0 });
            }
        } else if act == "gain_up" || act == "gain_down" {
            // the button lights, a step a press, repeating while held (on the F/A-18 GAIN is the sensor video's,
            // which Star Citizen doesn't have; the jet's button lights are on the lighting panel)
            if down {
                let step = if act == "gain_up" { 1 } else { -1 };
                self.step_lights(step as i64);
                self.c.light_repeat = Some((act.to_string(), step, self.c.t + LIGHT_HOLD_S));
            }
        } else if (act == "sym_up" || act == "sym_down") && self.c.book.is_some() && !self.page().raw_input() {
            if down {
                self.step_panel(if act == "sym_up" { -1 } else { 1 });
            }
        } else if down {
            self.c.popup_text(&act.to_uppercase().replace('_', " "), 0.8);
        }
        self.process();
    }

    /// Apply the current position of latching switches (on connect / after mapping).
    pub fn sync_held(&mut self) {
        if self.c.hw.mfd.is_none() {
            return;
        }
        let mapped = self.c.hw.mapped_actions();
        for act in HELD_ACTIONS.iter().filter(|a| mapped.contains(**a)) {
            // one with a job of its own does it when you use it, not because it's found in that position
            if self.c.hw.action_held(act) && !self.given_a_job(act) {
                self.do_action(act, true, true);
            }
        }
        self.c.off_switch = self.c.hw.action_held("power_off");
        if (mapped.contains("profile_1") || mapped.contains("profile_3"))
            && !mapped.contains("profile_2")
            && !self.c.hw.action_held("profile_1")
            && !self.c.hw.action_held("profile_3")
        {
            self.set_profile(2, true);
        }
        let naxes = self.c.hw.mfd.as_ref().map(|m| m.axes).unwrap_or(0);
        for a in 0..naxes {
            let v = self.c.hw.axis(a);
            match self.c.hw.axis_mapping(a) {
                Some(m) if m["action"] == json!("brightness") => self.set_brt_axis(v, &m, true),
                Some(m) if m["action"] == json!("lights") => self.set_lights_axis(v, &m, true),
                _ => {}
            }
        }
    }

    /// Keyboard shortcuts (window preview, or whenever the window has focus).
    fn on_key(&mut self, vk: u32) {
        if vk == window::VK_ESC {
            if self.c.page == PageId::Map {
                self.go_home();
            } else if self.c.window_mode {
                self.quit();
            }
            return;
        }
        if self.page().exclusive() {
            return;
        }
        match vk {
            0x31..=0x33 => self.set_profile((vk - 0x30) as u8, false),
            0x4E => self.step_lights(-1),
            0x44 => self.step_lights(1),
            window::VK_UP | window::VK_PLUS | window::VK_ADD => self.step_brt(1),
            window::VK_DOWN | window::VK_MINUS | window::VK_SUBTRACT => self.step_brt(-1),
            0x4F => self.c.off_switch = !self.c.off_switch,
            0x4D => self.goto(PageId::Map, true),
            0x54 => self.goto(PageId::Test, true),
            0x43 => self.goto(PageId::Cal, true),
            0x42 => self.play_startup("play it now"),
            _ => {}
        }
        self.process();
    }

    /// Clicking next to a label presses that OSB (handy in the window preview). x, y: in the panel's pixels.
    pub fn click(&mut self, px: f64, py: f64) {
        if self.page().exclusive() || !(self.display_on() || self.page().force_on()) {
            return;
        }
        let (vx, vy, s) = self.c.viewport();
        let (lx, ly) = (px - vx as f64, py - vy as f64);
        let lay = self.c.osb_layout();
        for n in 1..=20 {
            if osb_hit(n, s as f64, &lay).collidepoint(lx as i32, ly as i32) {
                self.press_osb(n);
                self.process();
                return;
            }
        }
    }

    fn on_window(&mut self, e: WinEvent) {
        match e {
            WinEvent::Quit => {
                if self.c.window_mode {
                    self.quit();
                }
            }
            WinEvent::Key(k) => self.on_key(k),
            WinEvent::Click(x, y) => {
                let Some(win) = &self.win else { return };
                let (sw, sh) = win.client_size();
                let (pw, ph) = self.c.panel_size;
                self.click(x as f64 * pw as f64 / sw.max(1) as f64, y as f64 * ph as f64 / sh.max(1) as f64);
            }
        }
    }

    // ---- loop ----

    /// Frames a second this MFD wants right now: fast while something moves, slow with the screen off.
    pub fn frame_rate(&self) -> f64 {
        let fps = util::f(&self.c.cfg, &["display", "fps"], 30.0).max(5.0);
        let on = self.display_on() || self.page().force_on();
        if self.animating() {
            ANIMATION_FPS
        } else if on {
            fps
        } else {
            10.0
        }
    }

    /// One frame: catch up by dt seconds, draw, and show it.
    pub fn step(&mut self, dt: f64) {
        let started = util::mono();
        self.update(dt);
        self.stats.update_s += util::mono() - started;
        // no screen to show it on (it's unplugged or off): drawing it would be work nobody sees
        let unseen = self.c.hardware && self.win.is_none();
        let t = self.c.t;
        let busy = t - self.last_input < INPUT_BUSY_S
            || self.c.tel().live
            || self.animating()
            || self.c.mirroring
            || alert_color(&self.c).is_some();
        let mut new = false;
        if !unseen && (busy || t - self.drawn_at >= IDLE_DRAW_S || t < self.drawn_at) {
            new = self.render();
            self.drawn_at = t;
            self.stats.drawn += 1;
        }
        let now = util::mono();
        if let Some(w) = &mut self.win {
            if new || now - self.shown_at >= SHOW_AGAIN_S {
                w.present(&self.panel);
                self.shown_at = now;
                self.stats.sent += 1;
                self.stats.show_s += util::mono() - now;
            }
        }
        let st = &mut self.stats;
        st.frames += 1;
        st.busy_s += util::mono() - started;
        if now - st.since >= STATS_S {
            if st.since > 0.0 {
                let secs = now - st.since;
                log::debug!("MFD {}: {} updates, {} drawn, {} glows, {} whole, {} sent in {secs:.0} s; {:.1}% of a core ({:.1}% updating, {:.1}% sending)",
                    self.c.station + 1, st.frames, st.drawn, st.glows, st.whole, st.sent, 100.0 * st.busy_s / secs, 100.0 * st.update_s / secs, 100.0 * st.show_s / secs);
            }
            *st = FrameStats { since: now, ..Default::default() };
        }
    }

    /// Is this window message for this MFD's window?
    pub fn owns_window(&self, id: isize) -> bool {
        self.win.as_ref().map(|w| w.id() == id).unwrap_or(false)
    }

    pub fn window_event(&mut self, e: WinEvent) {
        self.last_input = self.c.t;
        self.on_window(e);
    }

    pub fn running(&self) -> bool {
        self.c.running
    }

    pub fn update(&mut self, dt: f64) {
        self.c.t += dt;
        for e in self.c.hw.poll() {
            self.last_input = self.c.t;
            self.on_input(&e);
        }
        // the button lights go to the same MFD as the buttons (only when it's the MFD itself, by its USB ids, never a
        // controller that's merely named like one)
        if let (Some(l), Some(m)) = (&self.c.mfd_lights, &self.c.hw.mfd) {
            match m.model() {
                Some(config::Model::CarrierAce) => l.use_path(&m.path),
                Some(_) => l.leave_alone(),
                None => {}
            }
        }
        self.update_power();
        self.send_off_again();
        if let Some((act, step, when)) = self.c.light_repeat.clone() {
            if !self.c.held.contains(&act) {
                self.c.light_repeat = None;
            } else if self.c.t >= when {
                self.step_lights(step as i64);
                self.c.light_repeat = Some((act, step, self.c.t + LIGHT_REPEAT_S));
            }
        }
        if self.c.book.as_mut().map(|b| b.poll()).unwrap_or(false) {
            self.follow_book();
        }
        self.c.tel.update(dt);
        self.follow_maker();
        self.update_eject();
        let changes = {
            let c = &mut self.c;
            c.situation.update(c.tel.data(), c.t)
        };
        {
            let c = &mut self.c;
            let d = c.tel.data();
            let (hit, missile) = (d.live && lit(d.annun.get("HIT")), d.live && lit(d.annun.get("MISL")));
            c.story.update(d, c.t, hit || c.t < c.hit_test_until, missile || c.t < c.misl_preview_until);
        }
        self.remember_ship();
        if self.c.book.is_some() {
            self.update_auto();
        }
        effects::update(&mut self.c, dt, &changes);
        let p = self.c.page;
        self.pages.get(p).update(&mut self.c, dt);
        self.process();
        self.update_alerts();
        self.update_news();
        if let Some(d) = self.desk.as_mut() {
            d.update(&mut self.c);
        }
        if let (Some(_), Some(was)) = (&self.c.mfd_lights, self.c.mfd_was_on) {
            let level = self.light_level(was);
            self.c.mfd_lights.as_ref().unwrap().set(level);
        }
        if self.c.crt.active() {
            let lit = self.c.mfd_screen.as_ref().map(|s| s.lit()).unwrap_or(true);
            self.c.crt.update(dt, lit);
            if !self.c.crt.active() {
                log::info!("startup animation finished");
            }
        }
        if self.c.crt_off.active() {
            self.c.crt_off.update(dt, true);
        }
        if self.c.crt_down.active() {
            self.c.crt_down.update(dt, true);
        }
        if self.c.dirty_at.map(|d| self.c.t - d > 2.0).unwrap_or(false) {
            self.save_state();
        }
        if self.c.t >= self.c.next_mon_check {
            self.c.next_mon_check = self.c.t + MONITOR_CHECK_S;
            self.check_monitor();
        }
        if self.c.no_screen_notice_at.map(|t| self.c.t >= t).unwrap_or(false) {
            self.c.no_screen_notice_at = None;
            if self.c.mon.is_none() {
                if let Some(t) = &self.c.tray {
                    log::info!("still no MFD screen, so a notification says so");
                    t.notify(NO_SCREEN_NOTICE.0, NO_SCREEN_NOTICE.1);
                }
            }
        }
    }

    pub fn save_state(&mut self) {
        self.c.dirty_at = None;
        if self.c.args.snapshot.is_some() || self.c.no_save {
            return;
        }
        let c = &self.c;
        let mut state = json!({
            "brt": (c.brt * 1000.0).round() / 1000.0,
            "glow": c.glow,
            "lights": c.lights,
            "night": c.night,
            "profile": c.profile,
            "profile_pages": c.profile_pages.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
        });
        if let Some(b) = c.backlight {
            state["backlight"] = json!(b);
        }
        if let Some(book) = &c.book {
            state["panels"] = json!(book.current);
        }
        if !c.ships_seen.is_empty() {
            state["ships"] = json!(c.ships_seen);
        }
        config::save_state_in(&c.folder, &state);
    }

    // ---- drawing ----

    /// Draw what the screen should show now. False when that's the picture it already has.
    pub fn render(&mut self) -> bool {
        let (vx, vy, s) = self.c.viewport();
        let on = self.display_on() || self.page().force_on();
        let moving = self.c.crt.active() || self.c.crt_off.active() || self.c.crt_down.active();
        let was = self.placed.take();
        if on && !moving && !self.c.mirroring {
            let new = self.finish_page(s, alert_color(&self.c));
            self.placed = Some((vx, vy, s));
            if was == self.placed && new != New::All {
                if new == New::Nothing {
                    return false;
                }
                let (w, left) = (self.panel.w as usize, vx as usize);
                for (y, (a, b)) in self.glow.changed().iter().enumerate().filter(|(_, (a, b))| a < b) {
                    let (from, to) = (y * s as usize, (vy as usize + y) * w + left);
                    self.panel.px[to + a..to + b].copy_from_slice(&self.finished.px[from + a..from + b]);
                }
                return true;
            }
        }
        std::mem::swap(&mut self.panel, &mut self.spare);
        if (self.panel.w, self.panel.h) != (self.spare.w, self.spare.h) {
            self.panel = Surface::new(self.spare.w, self.spare.h);
        }
        self.redraw(vx, vy, s, on);
        self.panel.px != self.spare.px
    }

    /// The whole panel, from nothing.
    fn redraw(&mut self, vx: i32, vy: i32, s: i32, on: bool) {
        self.panel.fill_all((0, 0, 0));
        if self.c.show_hidden_area {
            draw_hidden(&self.c, &mut self.panel, vx, vy, s);
        }
        if self.placed.is_some() {
            self.panel.blit(&self.finished, vx, vy, Blend::Copy);
            return;
        }
        if !on {
            return;
        }
        let alert = if self.c.mirroring { None } else { alert_color(&self.c) };
        let which = [2usize, 0, 1].into_iter().find(|i| match i {
            0 => self.c.crt.active(),
            1 => self.c.crt_off.active(),
            _ => self.c.crt_down.active(),
        });
        match which {
            None => {
                let page = self.mirror_page(s);
                self.panel.blit(&page, vx, vy, Blend::Copy);
            }
            Some(i) => {
                let area = Rect::new(vx, vy, s, s);
                let shows = match i {
                    0 => self.c.crt.shows_page(),
                    1 => self.c.crt_off.shows_page(),
                    _ => self.c.crt_down.shows_page(),
                };
                let page = if !shows {
                    None
                } else if self.c.mirroring {
                    Some(self.mirror_page(s))
                } else {
                    Some(self.draw_page(s, None))
                };
                let (fg, level) = (self.c.paint.color("fg"), self.intensity());
                let crt = match i {
                    0 => &mut self.c.crt,
                    1 => &mut self.c.crt_off,
                    _ => &mut self.c.crt_down,
                };
                crt.draw(&mut self.panel, area, page.as_ref(), fg, level);
                if let Some(color) = alert {
                    let mut target = self.panel.sub(area);
                    self.draw_alert_on_top(&mut target, color);
                    self.panel.blit(&target, vx, vy, Blend::Copy);
                }
            }
        }
    }

    /// Work out "prompt" (thin parts) and "prompt_fill" (filled boxes) for the current glow.
    fn mix_white(&mut self) {
        let base = crate::render::rgb_of(&self.c.cfg["colors"]["prompt"]).unwrap_or((235, 235, 235));
        for (name, boost) in WHITE_GLOW {
            let k = 1.0 + boost * self.c.glow;
            let f = |v: u8| util::pyround(v as f64 / k) as u8;
            self.c.paint.colors.insert(name.to_string(), (f(base.0), f(base.1), f(base.2)));
        }
    }

    /// The finished page (glow and brightness included) for the visible square, with the alert frame around it if a
    /// color is given.
    pub fn draw_page(&mut self, s: i32, alert: Option<Rgb>) -> Surface {
        self.finish_page(s, alert);
        self.placed = None; // it may not be the page the panel shows
        self.finished.clone()
    }

    /// draw_page, into self.finished. Returns how much of it is new.
    fn finish_page(&mut self, s: i32, alert: Option<Rgb>) -> New {
        let mut sym = std::mem::replace(&mut self.sym, Surface::new(0, 0));
        if sym.w == s {
            sym.set_clip(None);
            sym.px.fill(0);
        } else {
            sym = Surface::new(s, s);
        }
        self.c.paint.scale.set(s as f64 / BASE);
        self.mix_white();
        self.c.soft_areas.borrow_mut().clear();
        self.c.fx_boxes.borrow_mut().clear();
        let c = &self.c;
        let page = self.pages.at(c.page);
        if c.t < c.signal_lost_until {
            draw_static(c, &mut sym, s, "SIGNAL LOST", "NO CARRIER");
        } else if effects::is_static(c) && effects::showing(c) {
            draw_static(c, &mut sym, s, "SIGNAL LOST", "NO LIFE SIGNS");
        } else {
            page.draw(c, &mut sym);
            draw_frame(c, page, &mut sym, s);
            effects::draw_over(c, &mut sym, s);
        }
        if let Some(col) = alert {
            draw_alert_frame(c, &mut sym, s, col);
        }
        let glowed = self.glow.apply(&sym, c.glow);
        self.sym = sym;
        self.stats.glows += glowed as u32;
        let finish = Finish {
            alert: alert.is_some(),
            soft_areas: c.soft_areas.borrow().clone(),
            fx_boxes: c.fx_boxes.borrow().clone(),
            intensity: self.intensity(),
        };
        let message = page.menu().is_some() || c.popup_showing();
        if !message && self.finish.as_ref() == Some(&finish) {
            if !glowed {
                return New::Nothing;
            }
            // nothing else has changed, so only what the glow changed has to be done again
            if !finish.alert {
                let (level, inside) = (dim_level(finish.intensity), Rect::new(0, 0, s, s));
                for (y, (a, b)) in self.glow.changed().iter().enumerate().filter(|(_, (a, b))| a < b) {
                    let (from, to) = (y * s as usize + a, y * s as usize + b);
                    let row = &mut self.finished.px[from..to];
                    row.copy_from_slice(&self.glow.picture()[from..to]);
                    dim_places(row, *a, y as i32, &finish.soft_areas, &finish.fx_boxes, &inside);
                    if let Some(k) = level {
                        crate::canvas::scale_row(row, k as u32);
                    }
                }
                return New::Parts;
            }
        }
        if self.finished.w != s {
            self.finished = Surface::new(s, s);
        }
        let out = &mut self.finished;
        out.px.copy_from_slice(self.glow.picture());
        if alert.is_some() {
            clear_frame_gaps(c, out, s);
        }
        let mut inside = Rect::new(0, 0, s, s);
        if alert.is_some() {
            let edge = rnd(frame_px(c) * s as f64 / BASE);
            inside = inside.inflate(-2 * edge, -2 * edge);
        }
        for (y, row) in out.px.chunks_exact_mut(s as usize).enumerate() {
            dim_places(row, 0, y as i32, &finish.soft_areas, &finish.fx_boxes, &inside);
        }
        draw_popup(c, page, out, s);
        dim_to(out, finish.intensity);
        self.finish = (!message).then_some(finish);
        self.stats.whole += 1;
        New::All
    }

    /// The alert frame by itself, over the startup animation, so neither one hides the other.
    fn draw_alert_on_top(&self, target: &mut Surface, color: Rgb) {
        let s = target.w;
        let mut frame = Surface::new(s, s);
        draw_alert_frame(&self.c, &mut frame, s, color);
        apply_glow(&mut frame, self.c.glow);
        clear_frame_gaps(&self.c, &mut frame, s);
        dim_to(&mut frame, self.intensity());
        ring(target, s, 0.0, frame_px(&self.c), (0, 0, 0));
        target.blit(&frame, 0, 0, Blend::Add);
    }

    // ---- tools ----

    /// Render each page to a PNG in out_dir.
    pub fn snapshot(&mut self, out_dir: &str) -> std::io::Result<()> {
        let out = std::path::Path::new(out_dir);
        std::fs::create_dir_all(out)?;
        for id in [PageId::Menu, PageId::Hsi, PageId::Sys, PageId::Ship, PageId::Test, PageId::Cal, PageId::Map] {
            self.c.brt = 1.0;
            self.c.popup = None;
            self.goto(id, false);
            for _ in 0..5 {
                self.update(0.3);
            }
            if id == PageId::Hsi {
                self.popup_brt();
            }
            self.render();
            let path = out.join(format!("{}.png", id.name().to_lowercase()));
            std::fs::write(&path, self.panel.png())?;
            println!("{}", path.display());
        }
        Ok(())
    }

    pub fn shutdown(&mut self) {
        if let Some(d) = self.desk.as_mut() {
            d.close();
        }
        self.c.keys.close(2.0);
        self.c.hw.close();
        if let Some(m) = &self.c.mirror {
            m.close();
        }
        if self.c.dirty_at.is_some() {
            self.save_state();
        }
        let restore = self.c.restore_on_exit;
        if let Some(l) = &self.c.mfd_lights {
            l.close(if restore { Some(percent_to_level(self.c.lights as f64)) } else { None }, 2.0);
        }
        if let Some(s) = &self.c.mfd_screen {
            if restore {
                if !s.close(Some(true), self.c.backlight, 3.0) {
                    log::warn!("couldn't confirm the MFD screen is on - if it's dark, push the BRT knob or restart the MFD app");
                }
            } else {
                s.close(None, None, 1.0);
            }
        }
        if let Some(t) = &mut self.c.tray {
            t.close();
        }
        self.c.sounds.close();
        self.win = None;
    }
}

/// Start another copy of this program that keeps running if this one closes.
pub fn start_program(args: &[&str]) {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let r = std::process::Command::new(&exe)
        .args(args)
        .current_dir(util::root())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = r {
        log::error!("couldn't start {}: {e}", exe.display());
    }
}

// ---- drawing that only reads the Core ----

/// While a missile warning is up, MENU's button is MISL CLR instead, on the pages where it would open MENU.
pub fn misl_button(c: &Core, page: &dyn Page) -> bool {
    c.misl_alert && !page.exclusive() && page.menu_button() && !page.labels(c).contains_key(&18)
}

/// What the brightness multiplies each color by (of 255), or None at full brightness.
fn dim_level(f: f64) -> Option<u8> {
    (f < 0.995).then(|| (255.0 * f).clamp(0.0, 255.0) as u8)
}

fn dim_to(surf: &mut Surface, f: f64) {
    if let Some(m) = dim_level(f) {
        surf.fill_blend((m, m, m), None, Blend::Mult);
    }
}

/// The dimmer places of row y, on part of that row that starts at x0: the widgets' softer areas, and the buttons that an
/// animation is dimming (where those overlap, the last one counts).
fn dim_places(row: &mut [u32], x0: usize, y: i32, soft: &[(Rect, f64)], boxes: &[(Rect, f64)], inside: &Rect) {
    let x1 = x0 + row.len();
    let part = |r: &Rect| {
        let (a, b) = ((r.x.max(0) as usize).max(x0), (r.right().max(0) as usize).min(x1));
        ((r.y..r.bottom()).contains(&y) && a < b).then(|| a - x0..b - x0)
    };
    for (r, level) in soft {
        if let Some(at) = part(r) {
            crate::canvas::scale_row(&mut row[at], util::pyround(255.0 * level) as u8 as u32);
        }
    }
    let here = |(r, level): &(Rect, f64)| Some((part(&r.clip(inside))?, util::pyround(255.0 * level) as u8 as u32));
    for (i, one) in boxes.iter().enumerate() {
        let Some((at, k)) = here(one) else { continue };
        // the pixels no later box has
        let mut from = at.start;
        while from < at.end {
            let mut to = at.end;
            let mut taken = None;
            for (other, _) in boxes[i + 1..].iter().filter_map(here) {
                if other.contains(&from) {
                    taken = taken.max(Some(other.end));
                } else if other.start > from {
                    to = to.min(other.start);
                }
            }
            match taken {
                Some(end) => from = end,
                None => {
                    crate::canvas::scale_row(&mut row[from..to], k);
                    from = to;
                }
            }
        }
    }
}

/// Faint static, a rolling band, and SIGNAL LOST.
fn draw_static(c: &Core, sym: &mut Surface, s: i32, title: &str, under: &str) {
    let p = &c.paint;
    let dim = p.color("dim");
    let mut rng = Rng::new((c.t * 15.0) as u64);
    for _ in 0..260 {
        let k = rng.uniform(0.12, 0.45);
        let (x, y, w) = (rng.range(0, s), rng.range(0, s), rng.range(p.px(2.0), p.px(34.0)));
        let col = (
            util::pyround(dim.0 as f64 * k) as u8,
            util::pyround(dim.1 as f64 * k) as u8,
            util::pyround(dim.2 as f64 * k) as u8,
        );
        sym.fill(col, Rect::new(x, y, w, p.px(2.0)));
    }
    let band = rnd((c.t * 0.35).rem_euclid(1.0) * s as f64);
    let k = |v: u8| util::pyround(v as f64 * 0.18) as u8;
    sym.fill((k(dim.0), k(dim.1), k(dim.2)), Rect::new(0, band, s, p.px(26.0)));
    let mid = rnd(s as f64 * 0.45);
    let mut r = Rect::new(0, 0, rnd(s as f64 * 0.6), p.px(120.0));
    r.set_center((s / 2, mid));
    p.tile(sym, r, (0u8, 0u8, 0u8), 0, 8.0);
    p.text(sym, title, (s as f64 / 2.0, (mid - p.px(16.0) - p.cap_shift(p.px(50.0))) as f64), 50.0, "fg", "center", 0);
    p.text(sym, under, (s as f64 / 2.0, (mid + p.px(34.0) - p.cap_shift(p.px(22.0))) as f64), 22.0, "dim", "center", 0);
}

/// Upright mark beside a button: "this is a button".
fn draw_mark(p: &Painter, sym: &mut Surface, ex: f64, ey: f64, side: char, black: bool, color: Rgb) {
    let (w, h) = if black { (p.px(4.0), p.px(BLACK_MARK_PX)) } else { (p.px(5.0), p.px(MARK_PX)) };
    let left = match side {
        'L' => rnd(ex) + p.px(EDGE_LINE_PX) - 1 - w / 2,
        'R' => rnd(ex) - p.px(EDGE_LINE_PX) - (w - 1 - w / 2),
        _ => rnd(ex) - w / 2,
    };
    let top = match side {
        'T' => rnd(ey) + p.px(2.0),
        'B' => rnd(ey) - p.px(2.0) - h,
        _ => rnd(ey) - h / 2,
    };
    sym.fill(color, Rect::new(left, top, w, h));
}

/// The labels beside the buttons, their marks, and the corners (NO MFD, the clock).
fn draw_frame(c: &Core, page: &dyn Page, sym: &mut Surface, s: i32) {
    if page.own_frame() {
        return;
    }
    let p = &c.paint;
    let sf = s as f64;
    let lay = c.osb_layout();
    let inset = util::f(&c.cfg, &["osb", "inset"], 0.0) * sf / BASE;
    let fs = util::f(&c.cfg, &["osb", "font_size"], 22.0);
    let mut labels: Labels = page.labels(c);
    if page.menu_button() && !labels.contains_key(&18) {
        labels.insert(
            18,
            if misl_button(c, page) {
                Label::full("MISL\nCLR", true, "missile")
            } else {
                Label::full("MENU", false, "dim")
            },
        );
    }
    let inner = page.inner_labels(c);
    let slider = page.slider_parts(c, sf);
    let mut osb10: Option<f64> = None;
    for black in [false, true] {
        let (labs, flash_state) = if black { (&inner, c.inner_flash) } else { (&labels, c.osb_flash) };
        for (n, lab) in labs {
            let n = *n;
            let (mut text, boxed, mut color) = (lab.text.clone(), lab.boxed, lab.color.clone());
            let (mut x, mut y, anchor) =
                if black { inner_anchor(n, sf, &lay, inset) } else { osb_anchor(n, sf, &lay, inset) };
            let (ex, ey, side) = if black { inner_edge_point(n, sf, &lay) } else { osb_edge_point(n, sf, &lay) };
            let thin = if color == "prompt_fill" { "prompt".to_string() } else { color.clone() };
            let tick =
                if black && p.is_normal(color.as_str()) { p.dim_of(color.as_str()) } else { p.color(thin.as_str()) };
            let bid = if black { format!("i{n}") } else { n.to_string() };
            let part = slider.get(&bid).copied();
            if part == Some("middle") {
                x += styles::inward(side).0 as f64 * p.px(styles::SLIDER_SHIFT) as f64;
            }
            let mut look = if text == "+" || text == "-" { Some(page.symbol_style(c, &bid)) } else { None };
            if look.as_deref() == Some("words") {
                text = if text == "+" { "INC".into() } else { "DEC".into() };
                look = None;
            }
            let bent = look.as_deref() == Some("bent_arrows") && (side == 'L' || side == 'R');
            if look.is_none() {
                text = effects::label_text(c, &bid, x / sf, y / sf, &text);
            }
            if page.osb_ticks() && inset >= p.px(22.0) as f64 && !bent && part != Some("end") {
                if c.style["marks"].as_str() == Some("upright") && c.style["black_marks"].as_str() == Some("12") {
                    draw_mark(p, sym, ex, ey, side, black, tick);
                } else {
                    styles::draw_mark(p, sym, ex, ey, side, black, tick, inset, &text, &c.style);
                }
            }
            if black {
                let size = |id: &str, text: &str| p.label_size(text, fs, &page.symbol_style(c, id));
                let osb = |n: u32| labels.get(&n).map(|l| size(&n.to_string(), &l.text));
                if let Some((lift, clear)) = inner_lift(p, n, size(&bid, &lab.text).0, sf, &lay, osb) {
                    let d = styles::inward(side).1 as f64;
                    y += d * lift;
                    if clear {
                        let (from, to) = (rnd(ey + d * p.px(18.0) as f64), rnd(y - d * p.px(1.0) as f64));
                        let w = p.px(1.0);
                        sym.fill(p.faint(), Rect::new(rnd(ex) - w / 2, from.min(to), w, (to - from).abs()));
                    }
                }
            }
            if (side == 'L' || side == 'R') && text != "+" && text != "-" {
                y -= p.cap_shift(p.px(fs)) as f64;
            }
            let flash = flash_state.0 == n && c.t - flash_state.1 < 0.15;
            if boxed == flash {
                color = thin.clone();
            }
            let inverse = boxed != flash;
            let k = effects::label_k(c, &bid, y / sf, x / sf);
            if bent {
                styles::draw_bent_arrow(p, sym, &text, ex, ey, side, inset, color.as_str().into(), tick, inverse);
            } else if let Some(look) = &look {
                p.symbol(sym, &text, (x, y), color.as_str(), anchor, inverse, look);
            } else {
                // a lit button is a tinted tile; a full block is for a press, or something that needs you
                let loud = ["warn", "alert", "missile", "prompt", "prompt_fill"].contains(&color.as_str());
                let look = match (inverse, boxed && !flash && !loud) {
                    (true, true) => TINT,
                    (true, false) => INVERSE,
                    _ => 0,
                };
                p.text(sym, &text, (x, y), fs, color.as_str(), anchor, look);
            }
            if k > 0.0 {
                let (w, h) = if look.is_none() && !bent { p.measure(&text, fs) } else { (p.px(44.0), p.px(44.0)) };
                let bx = Rect::new(0, 0, w, h).anchored(anchor, (rnd(x), rnd(y)));
                let bx = bx.union(&Rect::new(rnd(ex) - p.px(14.0), rnd(ey) - p.px(16.0), p.px(28.0), p.px(32.0)));
                c.fx_boxes.borrow_mut().push((bx.inflate(p.px(16.0), p.px(12.0)), effects::level(k)));
            }
            if !black && n == 10 {
                osb10 = Some(x + p.measure(&text, fs).0 as f64 / 2.0 + p.px(6.0) as f64);
            }
        }
    }
    let (cc, cs) = (sf * 0.033, 24.0);
    if c.hw.mfd.is_none() && c.args.snapshot.is_none() {
        p.text(sym, "NO MFD", (cc, sf - cc), cs, "warn", "bottomleft", 0);
    } else if c.tel().source != "TLM" {
        p.text(sym, c.tel().source, (cc, sf - cc), cs, "dim", "bottomleft", 0);
    }
    let mut clock = hangar::clock(util::now(), c.clock_style(), true);
    let mut size = cs;
    if let Some(o) = osb10 {
        let room = (sf - cc - p.px(4.0) as f64 - o - p.px(4.0) as f64) as i32;
        if p.measure(&clock, cs).0 > room {
            clock = clock.split(' ').next().unwrap_or("").to_string();
        }
        while size > 16.0 && p.measure(&clock, size).0 > room {
            size -= 2.0;
        }
    }
    p.text(sym, &clock, (sf - cc, cc), size, "dim", "topright", 0);
}

fn popup_rect(s: i32) -> Rect {
    let sf = s as f64;
    let (l, t, r, b) = (rnd(sf * POPUP_AREA.0), rnd(sf * POPUP_AREA.1), rnd(sf * POPUP_AREA.2), rnd(sf * POPUP_AREA.3));
    Rect::new(l, t, r - l, b - t)
}

/// Brightness, lights, contrast and short messages, on a solid panel, drawn after the page's glow and dimming.
fn draw_popup(c: &Core, page: &dyn Page, sym: &mut Surface, s: i32) {
    let menu = page.menu();
    if menu.is_none() && !c.popup_showing() {
        return;
    }
    if c.t < c.signal_lost_until
        || (effects::is_static(c) && effects::showing(c))
        || (menu.is_none() && page.covered(c))
    {
        return;
    }
    let area = popup_rect(s);
    if menu.is_none() {
        if let Some((Popup::Link(title, ship, at), _)) = &c.popup {
            effects::draw_banner(c, sym, s, title, ship, *at, area);
            return;
        }
    }
    let p = &c.paint;
    let mut panel = Surface::new(area.w, area.h);
    let border = panel.rect().inflate(-2 * p.px(5.0), -2 * p.px(5.0));
    p.tile(&mut panel, border, "fg", 3, 5.0);
    let inside = border.inflate(-2 * p.px(18.0), -2 * p.px(11.0));
    let size = 30.0;
    if let Some(m) = &menu {
        draw_menu(c, &mut panel, inside, m);
    } else {
        match &c.popup {
            Some((Popup::Text(text), _)) => {
                let mut size = 34.0;
                while size > 16.0 && (p.measure(text, size).0 > inside.w || p.measure(text, size).1 > inside.h) {
                    size -= 1.0;
                }
                p.text(
                    &mut panel,
                    text,
                    (inside.centerx() as f64, (inside.centery() - p.cap_shift(p.px(size))) as f64),
                    size,
                    "fg",
                    "center",
                    0,
                );
            }
            Some((kind, _)) => {
                let (label, level) = match kind {
                    Popup::Brt => ("BRT", c.brt),
                    Popup::Lights => ("LIGHTS", c.lights as f64 / 100.0),
                    _ => ("CONT", c.glow / GLOW_MAX),
                };
                let value = if *kind == Popup::Lights && c.lights == 0 {
                    "OFF".to_string()
                } else {
                    format!("{}%", util::pyround(level * 100.0))
                };
                let bar =
                    Rect::new(inside.x, 0, inside.w, p.px(22.0)).anchored("bottomleft", (inside.x, inside.bottom()));
                let y = ((inside.top() + bar.top() - p.px(6.0)).div_euclid(2) - p.cap_shift(p.px(size))) as f64;
                p.text(&mut panel, label, (inside.left() as f64, y), size, "fg", "midleft", 0);
                p.text(&mut panel, &value, (inside.right() as f64, y), size, "fg", "midright", 0);
                p.rect(&mut panel, bar, "fg", 2.0);
                let mut fill = bar.inflate(-2 * p.px(4.0), -2 * p.px(4.0));
                fill.w = rnd(fill.w as f64 * level.clamp(0.0, 1.0));
                if fill.w > 0 {
                    p.rect(&mut panel, fill, "fg", 0.0);
                }
            }
            None => return,
        }
    }
    apply_glow(&mut panel, c.glow);
    sym.blit(&panel, area.x, area.y, Blend::Copy);
}

/// A row of choices on the popup panel, the selected one filled in, over a bar that runs down to when it's used.
fn draw_menu(c: &Core, panel: &mut Surface, inside: Rect, menu: &Menu) {
    let (title, options, selected, left) = menu;
    let p = &c.paint;
    let (fill, thin) = if c.alerting() { ("fg", "fg") } else { ("prompt_fill", "prompt") };
    let mut bar =
        Rect::new(inside.x, 0, inside.w, p.px(6.0)).anchored("bottomleft", (inside.x, inside.bottom() + p.px(3.0)));
    let top = inside.top() - p.px(3.0);
    let box_h = bar.top() - p.px(8.0) - top;
    let (box_w, gap) = (p.px(48.0), p.px(8.0));
    let y = top + box_h / 2;
    let n = options.len() as i32;
    let x = inside.right() - n * box_w - (n - 1) * gap;
    let mut size = 28.0;
    while size > 14.0 && p.measure(title, size).0 > x - inside.left() - p.px(12.0) {
        size -= 1.0;
    }
    p.text(panel, title, (inside.left() as f64, (y - p.cap_shift(p.px(size))) as f64), size, "fg", "midleft", 0);
    for (i, option) in options.iter().enumerate() {
        let bx = Rect::new(x + i as i32 * (box_w + gap), top, box_w, box_h);
        let sel = i == *selected;
        p.tile(panel, bx, if sel { fill } else { "dim" }, if sel { 0 } else { 2 }, 5.0);
        let center = (bx.centerx() as f64, (bx.centery() - p.cap_shift(p.px(30.0))) as f64);
        if sel {
            p.text(panel, option, center, 30.0, (0u8, 0u8, 0u8), "center", 0);
        } else {
            p.text(panel, option, center, 30.0, "dim", "center", 0);
        }
    }
    bar.w = rnd(bar.w as f64 * left.clamp(0.0, 1.0));
    if bar.w > 0 {
        p.rect(panel, bar, thin, 0.0);
    }
}

/// The alert that's up: (its color, how bright the whole frame is, the parts that are brighter).
fn alert_look(c: &Core) -> Option<(Rgb, f64, alerts::Parts)> {
    if c.t < c.signal_lost_until || effects::alerts_hidden(c) {
        return None;
    }
    if c.misl_alert {
        let (k, parts) = alerts::missile_look(&c.alert_styles.missile, c.t);
        return Some((c.paint.color("missile"), k, parts));
    }
    if c.t < c.hit_until {
        let (k, parts) = alerts::hit_look(&c.alert_styles.hit, c.t - c.hit_at, c.t);
        return Some((c.paint.color("alert"), k, parts));
    }
    None
}

fn alert_color(c: &Core) -> Option<Rgb> {
    let (col, k, _) = alert_look(c)?;
    Some(if k >= 1.0 { col } else { shade(col, k) })
}

/// The bands of the alert frame on this page.
fn frame_bands(c: &Core) -> &'static [(f64, f64, f64)] {
    if c.page == PageId::Ship && c.cfg["ship_page"]["view"].is_string() {
        &THIN_FRAME
    } else {
        &FRAME_BANDS
    }
}

/// How far the alert frame comes in from the edge.
fn frame_px(c: &Core) -> f64 {
    frame_bands(c).last().map(|b| b.0 + b.1).unwrap_or(0.0)
}

fn ring(sym: &mut Surface, s: i32, offset: f64, width: f64, color: Rgb) {
    let o = rnd(offset * s as f64 / BASE);
    let w = rnd(width * s as f64 / BASE).max(1);
    sym.draw_rect(color, Rect::new(o, o, s - 2 * o, s - 2 * o), w);
}

/// Solid band whose inner edge breaks up into dimmer and dimmer lines, on black. Then the brighter parts.
fn draw_alert_frame(c: &Core, sym: &mut Surface, s: i32, color: Rgb) {
    ring(sym, s, 0.0, frame_px(c), (0, 0, 0));
    for (offset, width, level) in frame_bands(c).iter().copied() {
        ring(sym, s, offset, width, shade(color, level));
    }
    let Some((col, _, parts)) = alert_look(c) else { return };
    if parts.is_empty() {
        return;
    }
    let sf = s as f64;
    for (offset, width, band) in frame_bands(c).iter().copied() {
        let (o, w) = (rnd(offset * sf / BASE), rnd(width * sf / BASE).max(1));
        let length = (s - 2 * o) as f64;
        for (start, end, level) in &parts {
            let rgb = shade(col, band * level);
            for (side, a, b) in alerts::pieces(*start, *end) {
                let (a, b) = (rnd(a * length), rnd(b * length));
                if b > a {
                    let r = match side {
                        0 => Rect::new(o + a, o, b - a, w),
                        1 => Rect::new(s - o - w, o + a, w, b - a),
                        2 => Rect::new(s - o - b, s - o - w, b - a, w),
                        _ => Rect::new(o, s - o - b, w, b - a),
                    };
                    sym.fill(rgb, r);
                }
            }
        }
    }
}

/// The glow bleeds into the gaps between the lines; make them black again.
fn clear_frame_gaps(c: &Core, sym: &mut Surface, s: i32) {
    for pair in frame_bands(c).windows(2) {
        let ((offset, width, _), (following, _, _)) = (pair[0], pair[1]);
        ring(sym, s, offset + width, following - offset - width, (0, 0, 0));
    }
}

fn draw_hidden(c: &Core, panel: &mut Surface, vx: i32, vy: i32, s: i32) {
    let (pw, ph) = c.panel_size;
    let col = (22, 22, 22);
    if vy > 0 {
        panel.fill(col, Rect::new(0, 0, pw, vy));
        c.hint_paint.text(
            panel,
            "HIDDEN BEHIND THE MFD BEZEL\n(WINDOW PREVIEW ONLY)",
            (pw as f64 / 2.0, vy as f64 / 2.0),
            18.0,
            "fg",
            "center",
            0,
        );
    }
    if vy + s < ph {
        panel.fill(col, Rect::new(0, vy + s, pw, ph - vy - s));
    }
    if vx > 0 {
        panel.fill(col, Rect::new(0, vy, vx, s));
    }
    if vx + s < pw {
        panel.fill(col, Rect::new(vx + s, vy, pw - vx - s, s));
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// Every page draws without a crash and shows something: the drawing code's smoke test.
    #[test]
    fn every_page_draws() {
        let args = Args { snapshot: Some("test".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        for id in [PageId::Menu, PageId::Hsi, PageId::Sys, PageId::Ship, PageId::Test, PageId::Cal, PageId::Map] {
            app.goto(id, false);
            for _ in 0..3 {
                app.update(0.3);
            }
            app.render();
            let lit = app.panel.px.iter().filter(|p| **p & 0xffffff != 0).count();
            assert!(lit > 1000, "{id:?} drew almost nothing ({lit} pixels)");
        }
        app.shutdown();
    }

    /// A FMP18 display in place of a CarrierAce MFD: its own buttons, the panels on its green ones, and its position
    /// button. Its NIGHT/DAY knob is always on one of them, which must not hold the panels up.
    #[test]
    fn a_ddi_brings_its_own_buttons() {
        let args = Args { snapshot: Some("test".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        app.c.cfg["controls"]["mapped"] = json!(true);
        let ship = crate::panel::ready_made("ship").unwrap();
        app.use_panel(&ship);
        app.c.panel_used = Some(ship);
        assert!(app.c.cfg["sc_keys"]["buttons"]["i1"].is_object());
        let ddi = crate::hw::Mfd { vid: crate::hw::MOZA, pid: crate::hw::DDI, buttons: 29, ..Default::default() };
        app.c.hw.mfd = Some(ddi);
        app.handle_input(&HwEvent::Connected);
        assert_eq!(app.c.hw.button_action(9).as_deref(), Some("osb16"));
        let buttons = &app.c.cfg["sc_keys"]["buttons"];
        assert!(buttons["i1"].is_null());
        assert_eq!(buttons["12"]["preset"], json!("shields"));
        app.goto(PageId::Ship, true);
        let was = app.c.profile;
        app.handle_input(&HwEvent::Button(28, true));
        app.handle_input(&HwEvent::Button(28, false));
        assert_eq!(app.c.profile, was % 3 + 1);
        app.handle_input(&HwEvent::Button(21, true));
        assert!(app.c.night && app.c.held.iter().all(|a| HELD_ACTIONS.contains(&a.as_str())));
        app.handle_input(&HwEvent::Button(20, true));
        assert!(app.c.off_switch);
        app.shutdown();
    }

    /// A control with a job of its own does it when it's used, never because the MFD connects with it in that position.
    /// And a finished mapping lays the panel out for the buttons there are now.
    #[test]
    fn a_switch_with_its_own_job_waits_to_be_used() {
        let args = Args { snapshot: Some("test".into()), ..Default::default() };
        let mut cfg = config::with_defaults(&json!({}));
        cfg["controls"]["buttons"]["44"] = json!("mode_ngt");
        let dir = std::env::temp_dir().join(format!("scmfd-own-job-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = panel::Store::new(&dir);
        let _ = panel::load_settings(&store, true).unwrap();
        let mut app = App::new(args, cfg, Some(Box::new(crate::keys::Recorder::default())), Some(store));
        app.start();
        app.c.cfg["controls"]["mapped"] = json!(true);
        assert!(app.c.book.is_some());
        app.goto(PageId::Ship, true);
        app.c.hw.mfd = Some(crate::hw::Mfd { vid: crate::hw::WINCTRL, pid: 0xBEE0, buttons: 50, ..Default::default() });
        app.c.hw.hold_for_test(&[44]);
        // its usual job: the position it's in counts at once
        assert!(!app.c.night);
        app.handle_input(&HwEvent::Connected);
        assert!(app.c.night);
        // another job: nothing happens until it's used
        app.c.night = false;
        app.c.book.as_mut().unwrap().controls = json!({"mode_ngt": {"does": "open", "panel": "panel-2"}});
        let was = app.c.panel_id.clone();
        app.goto(PageId::Ship, true);
        app.handle_input(&HwEvent::Connected);
        assert_eq!((app.c.panel_id.clone(), app.c.night), (was.clone(), false));
        // while the MFD is off, the first use only turns it on, as with any button
        app.c.power = PowerRules::new(true, 1.0, 1.0, 0.0, false, true);
        assert!(!app.c.power.on);
        app.handle_input(&HwEvent::Button(43, true));
        assert_eq!((app.c.power.on, app.c.panel_id.clone()), (true, was));
        app.handle_input(&HwEvent::Button(43, false));
        app.handle_input(&HwEvent::Button(43, true));
        assert_eq!(app.c.panel_id.as_deref(), Some("panel-2"));

        let ship = crate::panel::ready_made("ship").unwrap();
        app.use_panel(&ship);
        app.c.panel_used = Some(ship);
        assert!(app.c.cfg["sc_keys"]["buttons"]["i1"].is_object());
        let green: serde_json::Map<String, Json> =
            (1..=20).map(|b| (b.to_string(), json!(format!("osb{b}")))).collect();
        app.c.cfg["controls"]["buttons"] = Json::Object(green);
        app.c.req.push(Req::FinishMapping);
        app.process();
        assert!(app.c.cfg["sc_keys"]["buttons"]["i1"].is_null());
        app.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Dimming part of a row gives what dimming the whole screen through a mask does, wherever the boxes overlap.
    #[test]
    fn dimmer_places_are_the_same_as_with_a_mask() {
        let (w, h) = (90, 40);
        let mut rng = Rng::new(7);
        for round in 0..200 {
            let mut page = Surface::new(w, h);
            page.px.iter_mut().for_each(|p| *p = rng.range(0, 0xFF_FFFF) as u32);
            let mut some = |n: i32| -> Vec<(Rect, f64)> {
                let mut one = || Rect::new(rng.range(-20, w), rng.range(-10, h), rng.range(1, 50), rng.range(1, 25));
                let rects: Vec<Rect> = (0..n).map(|_| one()).collect();
                rects.into_iter().map(|r| (r, rng.uniform(0.0, 1.0))).collect()
            };
            let (soft, boxes) = (some(round % 3), some(round % 6));
            let inside = Rect::new(0, 0, w, h).inflate(-2 * (round % 4), -2 * (round % 4));
            let grey = |level: f64| [util::pyround(255.0 * level) as u8; 3].into();
            let mut wanted = page.clone();
            for (r, level) in &soft {
                wanted.fill_blend(grey(*level), Some(*r), Blend::Mult);
            }
            let mut mask = Surface::new(w, h);
            mask.fill_all((255, 255, 255));
            for (r, level) in &boxes {
                mask.fill(grey(*level), r.clip(&inside));
            }
            wanted.blit(&mask, 0, 0, Blend::Mult);
            let (a, b) = (round as usize % 40, 90 - round as usize % 37);
            for y in 0..h as usize {
                let at = y * w as usize + a..y * w as usize + b;
                dim_places(&mut page.px[at.clone()], a, y as i32, &soft, &boxes, &inside);
                assert!(page.px[at.clone()] == wanted.px[at], "round {round}, row {y}");
            }
        }
    }

    /// Drawing only what changed gives the same screen as drawing it all, whatever changes.
    #[test]
    fn a_part_redrawn_is_the_same_as_all_of_it() {
        use crate::preview::MadeUpShip;
        let args = Args { snapshot: Some("test".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        let mut ship = MadeUpShip::new();
        ship.named("F7A", "Anvil", "jump");
        app.c.tel = Box::new(ship);
        app.goto(PageId::Ship, false);
        // with dimmer areas on it (the exec hangar's), then as it is
        let mut flight = crate::panel::ready_made("mixed").unwrap();
        flight["widgets"] = json!({"top": [{"type": "heading"}, {"type": "flight"}],
            "middle": [{"type": "landing"}, {"type": "warnings"}], "bottom": [{"type": "quantum"}, {"type": "fuel"}]});
        let mut hangar = flight.clone();
        hangar["widgets"]["bottom"] = json!([{"type": "hangar"}]);
        app.use_panel(&hangar);
        let (mut parts, mut soft, mut views) = (0, 0, 0);
        for step in 0..150 {
            app.c.tel.as_any().downcast_mut::<MadeUpShip>().unwrap().set_speed((step * 37 % 1500) as f64);
            match step {
                10 => app.c.brt = 0.4,
                20 => app.c.popup_text("HELLO", 0.3),
                30 => app.c.misl_preview_until = app.c.t + 0.5,
                45 => app.goto(PageId::Hsi, false),
                50 => {
                    app.use_panel(&flight);
                    app.goto(PageId::Ship, false);
                }
                // the pages that change with the flight
                80 => app.use_panel(&crate::panel::ready_made("fly").unwrap()),
                105 => app.use_panel(&crate::panel::ready_made("fight").unwrap()),
                130 => app.use_panel(&crate::panel::ready_made("ship").unwrap()),
                _ => {}
            }
            app.update(0.1);
            let before = app.panel.px.clone();
            let whole = app.stats.whole;
            let new = app.render();
            assert_eq!(new, app.panel.px != before, "step {step}: whether it's new");
            let part = new && app.stats.whole == whole;
            parts += part as u32;
            views += (part && step > 80) as u32;
            soft += (part && !app.c.soft_areas.borrow().is_empty()) as u32;
            // drawn again from nothing, with the app's own kept pictures put back afterwards
            let same = |app: &mut App| {
                let quick = app.panel.px.clone();
                let kept = (app.placed.take(), app.finish.take(), std::mem::take(&mut app.glow));
                let finished = app.finished.clone();
                app.render();
                let same = app.panel.px == quick;
                (app.placed, app.finish, app.glow) = kept;
                app.finished = finished;
                app.panel.px = quick;
                same
            };
            // the hangar's countdown can go on by a second in between; anything really left over is still there after
            // another go
            if !same(&mut app) {
                app.render();
                assert!(same(&mut app), "step {step} isn't the same picture");
            }
        }
        assert!(parts > 20 && soft > 10, "only {parts} frames were drawn in part, {soft} of them with dimmer areas");
        assert!(views > 20, "only {views} frames of FLY, SHIP and FIGHT were drawn in part");
        app.shutdown();
    }

    /// Each ready-made panel's widgets fit, and each one draws something with a ship to show.
    #[test]
    fn ready_made_panels_draw() {
        let args = Args { snapshot: Some("test".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        app.c.tel = Box::new(crate::preview::MadeUpShip::new());
        app.goto(PageId::Ship, false);
        let lit_with = |app: &mut App, panel: &Json| {
            app.use_panel(panel);
            app.update(0.1);
            app.render();
            app.panel.px.iter().filter(|p| **p & 0xffffff != 0).count()
        };
        for (id, _, _, _) in crate::panel::READY_MADE {
            let panel = crate::panel::ready_made(id).unwrap_or_else(|| panic!("{id} can't be read"));
            for area in crate::layout::AREA_NAMES {
                let items = crate::layout::area_items(&panel["widgets"], area);
                assert!(crate::layout::arrange(area, &items).is_ok(), "{id}: its {area} widgets don't fit");
            }
            // each widget drawn from the ship's data, alone on the panel, shows something (Game.log, the hangar and
            // the server aren't there in a test, and the warnings are empty while all is well)
            let mut empty = panel.clone();
            empty["widgets"] = json!({"top": [], "middle": [], "bottom": []});
            let none = lit_with(&mut app, &empty);
            for area in crate::layout::AREA_NAMES {
                for item in crate::layout::area_items(&panel["widgets"], area) {
                    if ["place", "status", "hangar", "server", "warnings"]
                        .contains(&item["type"].as_str().unwrap_or(""))
                    {
                        continue;
                    }
                    let mut alone = empty.clone();
                    alone["widgets"][area] = json!([item]);
                    let lit = lit_with(&mut app, &alone);
                    assert!(
                        lit > none + 200,
                        "{id}: the {} widget drew nothing ({lit} vs {none} pixels)",
                        item["type"]
                    );
                }
            }
        }
        app.shutdown();
    }

    /// What a scene is made of: the ship before, and how it changes, on the way to one picture.
    type Change = fn(&mut crate::telemetry::ShipData);

    /// Every page of FLY, SHIP and FIGHT, reached the way a flight does: (its name, the panel, before, after, seconds
    /// between the change and the picture).
    fn scenes() -> Vec<(&'static str, &'static str, Change, Change, f64)> {
        use crate::telemetry::{Jump, ShipData};
        fn all(d: &mut ShipData, on: bool) {
            d.power.values_mut().for_each(|v| *v = on);
        }
        fn parked(d: &mut ShipData) {
            all(d, false);
            (d.landed, d.gear, d.radar_alt) = (Some(true), Some("DEPLOYED".into()), Some(0.0));
            (d.speed, d.vsi, d.g) = (Some(0.0), Some(0.0), Some((1.0, 1.0)));
        }
        fn low(d: &mut ShipData, alt: f64, vsi: f64) {
            (d.gear, d.radar_alt, d.vsi) = (Some("DEPLOYED".into()), Some(alt), Some(vsi));
            (d.speed, d.lights) = (Some(14.0), Some(true));
        }
        fn nav(d: &mut ShipData) {
            (d.master_mode, d.nav) = (Some(("NAV", true)), true);
            for k in ["WPN", "SHLD"] {
                d.power.insert(k.into(), false);
            }
            (d.speed, d.altitude) = (Some(1204.0), Some(21_000.0));
            (d.wp_name, d.wp_range) = (Some("CRUSADER".into()), Some(31.4e6));
            d.place = ["STANTON", "MICROTECH"].map(String::from).to_vec();
        }
        fn jump(d: &mut ShipData, state: &str) {
            nav(d);
            d.jump = Some(Jump { state: state.into(), spool: 1.0, calibration: 0.62, eta: Some(204.0) });
        }
        fn hurt(d: &mut ShipData) {
            (d.shield, d.shield_faces, d.hull) = (Some(0.39), vec![0.7, 0.55, 0.0, 0.3], Some(0.42));
            (d.h2, d.boost) = (Some(0.31), Some((false, Some(0.35))));
            (d.decoys, d.noise) = (Some(11), Some(2));
            d.weapons[3].ready = false;
        }
        fn foot(d: &mut ShipData) {
            (d.ship, d.on_foot, d.locomotion) = (None, Some(true), Some("ON_FOOT".into()));
            (d.water, d.health, d.oxygen) = (Some(0.22), Some(0.82), Some(0.93));
            (d.armistice, d.breathable) = (Some(true), Some(true));
        }
        let same: Change = |_| {};
        let hit: Change = |d| {
            hurt(d);
            d.annun.insert("MISL".into(), "MAJOR_FLASHING".into());
        };
        vec![
            ("FlyParked", "fly", parked, same, 1.0),
            (
                "FlyTakeoff",
                "fly",
                parked,
                |d| {
                    all(d, true);
                    d.landed = Some(false);
                    low(d, 12.0, 6.0);
                },
                3.0,
            ),
            (
                "FlyCruise",
                "fly",
                |d| {
                    nav(d);
                    d.gear = Some("DEPLOYED".into());
                    d.power.insert("SHLD".into(), false);
                },
                |d| d.gear = Some("RETRACTED".into()),
                5.0,
            ),
            ("FlyAlign", "fly", nav, |d| jump(d, "ALIGNING"), 3.0),
            (
                "FlyTravel",
                "fly",
                |d| jump(d, "ALIGNING"),
                |d| {
                    // the first time round it's the start of the jump
                    let far = d.wp_range;
                    jump(d, "TRAVELING");
                    d.wp_range = far.map(|_| 31.4e6);
                },
                6.0,
            ),
            ("FlyFight", "fly", same, hit, 0.3),
            ("FlyLanding", "fly", |d| low(d, 80.0, -3.0), |d| low(d, 38.0, -12.0), 3.0),
            (
                "ShipStart",
                "ship",
                |d| {
                    parked(d);
                    d.power.insert("PWR".into(), true);
                    d.power.insert("LIFE".into(), true);
                    (d.doors_open, d.doors_locked) = (Some(true), Some(false));
                },
                same,
                1.0,
            ),
            ("ShipNormal", "ship", |d| d.doors_locked = Some(false), |d| d.doors_locked = Some(true), 6.0),
            ("ShipNav", "ship", same, nav, 6.0),
            (
                "ShipDamage",
                "ship",
                same,
                |d| {
                    hurt(d);
                    d.power.insert("THR".into(), false);
                    d.annun.insert("COOL".into(), "MINOR_ON".into());
                },
                3.0,
            ),
            (
                "FightReady",
                "fight",
                nav,
                |d| {
                    d.master_mode = Some(("SCM", true));
                    d.nav = false;
                    all(d, true);
                },
                6.0,
            ),
            ("FightAttack", "fight", same, hit, 0.3),
            ("FightNav", "fight", same, nav, 6.0),
            ("FightParked", "fight", parked, same, 1.0),
            ("FootPlace", "fly", same, foot, 3.0),
            ("FootBody", "ship", same, foot, 3.0),
            ("FootHangar", "fight", same, foot, 3.0),
        ]
    }

    fn go_through(app: &mut App, panel: &str, before: Change, after: Change, wait: f64) {
        app.c.story.reset();
        app.c.popup = None;
        app.c.hit_until = -1.0;
        app.c.situation.reset();
        app.c.tel = Box::new(crate::preview::MadeUpShip::new());
        app.goto(PageId::Ship, false);
        let mut panel = crate::panel::ready_made(panel).unwrap();
        for b in panel["buttons"].as_object_mut().unwrap().values_mut().filter(|b| b["keys"] == json!("")) {
            b["keys"] = json!("f9");
        }
        app.use_panel(&panel);
        for (change, secs) in [(before, 1.0), (after, wait)] {
            let ship = app.c.tel.as_any().downcast_mut::<crate::preview::MadeUpShip>().unwrap();
            change(ship.data_mut());
            for _ in 0..(secs * 10.0_f64).round() as u32 {
                app.pages.ship.fg_ok = true;
                app.pages.ship.next_fg = f64::MAX;
                app.update(0.1);
            }
        }
        effects::reset(&mut app.c);
    }

    /// Pictures of every page of FLY, SHIP and FIGHT: cargo test --release view_screens -- --ignored
    /// They're written to SCMFD_SCREENS, or target/screens.
    #[test]
    #[ignore]
    fn view_screens() {
        let out = std::path::PathBuf::from(std::env::var("SCMFD_SCREENS").unwrap_or("target/screens".into()));
        std::fs::create_dir_all(&out).unwrap();
        let args = Args { snapshot: Some("screens".into()), ..Default::default() };
        let mut cfg = config::with_defaults(&json!({}));
        cfg["display"]["viewport"] = json!([0, 0, 768]);
        cfg["display"]["clock"] = json!("24h");
        let mut app = App::new(args, cfg, Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        app.c.panel_size = (768, 1024);
        app.panel = Surface::new(768, 1024);
        app.spare = Surface::new(768, 1024);
        for (name, panel, before, after, wait) in scenes() {
            go_through(&mut app, panel, before, after, wait);
            app.render();
            let (x, y, s) = app.c.viewport();
            std::fs::write(out.join(format!("{name}.png")), app.panel.sub(Rect::new(x, y, s, s)).png()).unwrap();
        }
    }

    /// The same on a FMP18 display: cargo test --release square_screens -- --ignored
    #[test]
    #[ignore]
    fn square_screens() {
        let out = std::path::PathBuf::from(std::env::var("SCMFD_SCREENS").unwrap_or("target/screens".into()));
        std::fs::create_dir_all(&out).unwrap();
        let args = Args { snapshot: Some("screens".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        app.set_panel(800, 800, false);
        app.spare = Surface::new(800, 800);
        config::fit_buttons(&mut app.c.cfg, config::Model::Ddi);
        for (name, panel, before, after, wait) in scenes() {
            go_through(&mut app, panel, before, after, wait);
            app.render();
            std::fs::write(out.join(format!("ddi-{name}.png")), app.panel.png()).unwrap();
        }
        for (page, name) in [(PageId::Cal, "cal"), (PageId::Menu, "menu"), (PageId::Map, "map")] {
            app.goto(page, false);
            app.update(0.1);
            app.render();
            std::fs::write(out.join(format!("ddi-{name}.png")), app.panel.png()).unwrap();
        }
    }

    /// Pictures of the ready-made panels for a few makers' ships, to look at: cargo test --release screens -- --ignored
    /// They're written to SCMFD_SCREENS, or target/screens.
    #[test]
    #[ignore]
    fn screens() {
        use crate::preview::MadeUpShip;
        let out = std::path::PathBuf::from(std::env::var("SCMFD_SCREENS").unwrap_or("target/screens".into()));
        std::fs::create_dir_all(&out).unwrap();
        let args = Args { snapshot: Some("screens".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        let shoot = |app: &mut App, name: &str| {
            app.update(0.1);
            app.pages.ship.fg_ok = true;
            app.render();
            let (x, y, s) = app.c.viewport();
            std::fs::write(out.join(format!("{name}.png")), app.panel.sub(Rect::new(x, y, s, s)).png()).unwrap();
        };
        for (maker, ship) in [("ORIGIN", "ORIGIN 325A"), ("RSI", "RSI ZEUS CL")] {
            for (scene, panels) in [("scm", ["fly", "ship", "fight", "mixed"]), ("jump", ["fly", "", "", ""])] {
                for id in panels.iter().filter(|p| !p.is_empty()) {
                    let mut tel = MadeUpShip::new();
                    tel.named(ship, maker, scene);
                    app.c.tel = Box::new(tel);
                    app.goto(PageId::Ship, false);
                    let panel = crate::panel::ready_made(id).unwrap();
                    app.use_panel(&panel);
                    app.pages.ship.fg_ok = true;
                    shoot(&mut app, &format!("{}-{scene}-{id}", maker.to_lowercase()));
                }
            }
            for (page, name) in [(PageId::Sys, "sys"), (PageId::Hsi, "hsi"), (PageId::Menu, "menu")] {
                app.goto(page, false);
                shoot(&mut app, &format!("{}-page-{name}", maker.to_lowercase()));
            }
        }
    }

    /// cargo test --release frame_time -- --ignored --nocapture
    #[test]
    #[ignore]
    fn frame_time() {
        let args = Args { snapshot: Some("bench".into()), ..Default::default() };
        let mut app =
            App::new(args, config::with_defaults(&json!({})), Some(Box::new(crate::keys::Recorder::default())), None);
        app.start();
        app.c.tel = Box::new(crate::preview::MadeUpShip::new());
        app.goto(PageId::Ship, false);
        let s = app.c.viewport().2;
        // the middle of the runs: a mean would count what else the PC was doing
        let time = |name: &str, f: &mut dyn FnMut()| {
            let mut took: Vec<f64> = (0..200)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!("{name:<34} {:>7.3} ms", took[took.len() / 2]);
        };
        for (id, _, _, _) in crate::panel::READY_MADE {
            app.use_panel(&crate::panel::ready_made(id).unwrap());
            time(&format!("{id}: the page, nothing new"), &mut || {
                app.render();
            });
            time(&format!("{id}: the page, and its glow"), &mut || {
                app.glow = Glow::default();
                app.render();
            });
            // as in flight: the speed is new, and the heading has moved a little
            let mut n = 0;
            time(&format!("{id}: the page, as in flight"), &mut || {
                n += 1;
                app.c.tel.as_any().downcast_mut::<crate::preview::MadeUpShip>().unwrap().set_speed(n as f64);
                app.c.tel.update(1.0 / 20.0);
                app.render();
            });
            // and with the pauses the app has between frames, when the processor slows down and forgets
            let mut took: Vec<f64> = (0..40)
                .map(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                    n += 1;
                    app.c.tel.as_any().downcast_mut::<crate::preview::MadeUpShip>().unwrap().set_speed(n as f64);
                    app.c.tel.update(1.0 / 20.0);
                    let start = std::time::Instant::now();
                    app.render();
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!("{:<36} {:.3} ms", format!("{id}: as in flight, with pauses"), took[took.len() / 2]);
        }
        // where the drawing of FLY, SHIP and FIGHT goes
        for id in ["fly", "ship", "fight", "mixed"] {
            app.use_panel(&crate::panel::ready_made(id).unwrap());
            for _ in 0..40 {
                app.update(0.1);
            }
            let mut sym = Surface::new(s, s);
            time(&format!("{id}: drawing only"), &mut || app.pages.at(PageId::Ship).draw(&app.c, &mut sym));
        }
        time("update", &mut || app.update(1.0 / 30.0));
        time("signals", &mut || drop(crate::signals::star_citizen(&app.c, true)));
        let mut sym = Surface::new(s, s);
        app.pages.at(PageId::Ship).draw(&app.c, &mut sym);
        time("widgets and labels", &mut || app.pages.at(PageId::Ship).draw(&app.c, &mut sym));
        time("glow", &mut || apply_glow(&mut sym, 1.0));
        time("  shrink to a third", &mut || drop(sym.smoothscale(s / 3, s / 3)));
        let small = Surface::new(s / 3, s / 3);
        time("  enlarge again", &mut || drop(small.smoothscale(s, s)));
        let other = sym.clone();
        time("  add", &mut || sym.blit(&other, 0, 0, Blend::Add));
        time("dim", &mut || dim_to(&mut sym, 0.9));
        time("text", &mut || {
            app.c.paint.text(&mut sym, "FLT RDY", (100.0, 100.0), 22.0, "fg", "center", 0);
        });
    }
}
