//! The other WINCTRL panels on the desk, run by MFD 1: the MCDU, the UFC + HUD panel, the ECAM, and the FCU with
//! its EFIS panels. This is what the app sees of
//! them: their keys in, their screens and lamps out a few times a second (each panel is written only on change), their
//! settings from config.json or the editor's Settings tab, and what they are now, for that tab.
use crate::core::Core;
use crate::ecam::{self, Ecam, EcamUi};
use crate::fcu::{self, Fcu, FcuUi};
use crate::mcdu::{self, Mcdu};
use crate::mcdu_pages::{self, McduUi};
use crate::ufc::{self, Ufc};
use crate::ufc_pages::{self, UfcUi};
use crate::util::Json;
use serde_json::json;

const EVERY_S: f64 = 0.25;
/// A level changed by hand (a knob, BRT/DIM) is saved this long after the last change, not on every step.
const SAVE_AFTER_S: f64 = 2.0;

pub struct Desk {
    mcdu: Option<(Mcdu, McduUi)>,
    ufc: Option<(Ufc, UfcUi)>,
    ecam: Option<(Ecam, EcamUi)>,
    fcu: Option<(Fcu, FcuUi)>,
    next: f64,
    /// when to save levels changed by hand
    save_at: Option<f64>,
    /// levels a knob set for every MFD, for the loop that runs them to hand out: (job, 0 to 1)
    pub mfd_levels: Vec<(String, f64)>,
    /// what the MCDU was last given (its screen and lit indicators), for the editor's picture of it
    mcdu_shown: Option<(mcdu::Screen, Vec<u8>)>,
}

fn enabled(cfg: &Json) -> bool {
    cfg["enabled"] != json!(false)
}

fn start_mcdu(cfg: &Json) -> (Mcdu, McduUi) {
    (Mcdu::new(cfg), McduUi::new(cfg))
}

fn start_ufc(cfg: &Json) -> (Ufc, UfcUi) {
    let ui = UfcUi::new(cfg);
    (Ufc::new(ui.lamps.clone()), ui)
}

fn start_ecam(cfg: &Json) -> (Ecam, EcamUi) {
    let ui = EcamUi::new(cfg);
    (Ecam::new(ui.lamps_from(&Default::default())), ui)
}

/// The FCU is used only when switched on: its glass and lamps are from notes, not yet checked on the panel itself.
fn fcu_enabled(cfg: &Json) -> bool {
    cfg["enabled"] == json!(true)
}

fn start_fcu(cfg: &Json) -> (Fcu, FcuUi) {
    let ui = FcuUi::new(cfg);
    (Fcu::new(ui.levels.clone()), ui)
}

/// Whether keys sent now would reach the game (the window it sends to is in front, or none is set).
pub fn game_in_front(c: &Core) -> bool {
    let target = c.cfg["sc_keys"]["send_to"].as_str().unwrap_or("").to_lowercase();
    target.is_empty() || c.foreground_exe() == target
}

fn level_pct(v: u8) -> i64 {
    (v as f64 / 2.55).round() as i64
}

fn pairs(l: &[(&str, &str)]) -> Json {
    l.iter().map(|(a, b)| json!([a, b])).collect()
}

/// Each UFC window for the editor: its binding, what it shows now, and what's wrong with it.
fn ufc_windows(ui: &UfcUi, s: &crate::signals::Signals) -> Json {
    ufc_pages::windows()
        .iter()
        .filter_map(|(key, title, letters, _)| {
            let b = ui.binding(key)?;
            let shows = match *key {
                "scratchpad" => format!("{:<2} {:>7}", b.text, ufc_pages::scratch_text(b, s)),
                k if k.starts_with("comm") => ufc_pages::comm_count(b, s).map(|n| n.to_string()).unwrap_or_default(),
                _ => format!("{}{:<4}", if b.lit(s) { ":" } else { " " }, ufc_pages::option_text(b, s)),
            };
            let current = b.value(s).map(|v| v.json());
            Some(json!({
                "key": key, "title": title, "letters": letters,
                "choice": b.choice, "text": b.text, "value": b.value, "lit": b.lit,
                "shows": shows, "now": current, "on": b.lit(s),
                "error": b.error, "unknown": b.unknown_signals(),
            }))
        })
        .collect()
}

/// A window's choices for the editor: [id, title]. A family (`power:*`) becomes one per member the game gives now.
fn choice_list(w: &crate::games::Window, s: &crate::signals::Signals) -> Json {
    let mut out = Vec::new();
    for c in &w.choices {
        if !c.id.ends_with('*') {
            out.push(json!([c.id, c.title]));
            continue;
        }
        // the family's signals: the name before the first `.*` in its binding (`caution.` in `left(caution.*, 3)`)
        let src = if c.lit.contains(".*") { &c.lit } else { &c.value };
        let prefix = src.find(".*").map(|i| {
            let head = &src[..i];
            let start = head.rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.')).map_or(0, |j| j + 1);
            format!("{}.", &head[start..])
        });
        let (Some(family), Some(prefix)) = (c.id.strip_suffix('*'), prefix.filter(|p| p.len() > 1)) else {
            continue;
        };
        let prefix = prefix.as_str();
        let before = out.len();
        for (name, _) in s.iter() {
            if let Some(member) = name.strip_prefix(prefix) {
                if let Some(m) = w.choice(&format!("{family}{member}")) {
                    out.push(json!([m.id, m.title]));
                }
            }
        }
        // the game isn't saying which there are (it isn't running): the defaults that are of this family, at least
        if out.len() == before {
            for d in w.default.iter().filter(|d| d.starts_with(family)) {
                if let Some(m) = w.choice(d).filter(|_| !out.iter().any(|o| o[0] == json!(d))) {
                    out.push(json!([m.id, m.title]));
                }
            }
        }
    }
    json!(out)
}

/// The pack's signals for the editor, with their value now: [name, title, unit, group, kind, value or null]. A family
/// (`power.*`) is listed, then each member the game gives now.
fn signal_list(pack: &crate::games::Pack, s: &crate::signals::Signals) -> Json {
    let mut out = Vec::new();
    // by group, in the pack's order of groups (one it doesn't list goes last)
    let rank = |g: &str| pack.groups.iter().position(|x| x == g).unwrap_or(usize::MAX);
    let mut infos: Vec<&crate::games::SignalInfo> = pack.signals.iter().collect();
    infos.sort_by_key(|i| rank(&i.group));
    for i in infos {
        match i.name.strip_suffix('*') {
            Some(prefix) => {
                out.push(json!([i.name, i.title, i.unit, i.group, i.kind, null]));
                for (name, v) in s.iter().filter(|(n, _)| n.starts_with(prefix)) {
                    out.push(json!([name, "", i.unit, i.group, i.kind, v.json()]));
                }
            }
            None => out.push(json!([i.name, i.title, i.unit, i.group, i.kind, s.get(&i.name).map(|v| v.json())])),
        }
    }
    json!(out)
}

impl Desk {
    pub fn new(cfg: &Json) -> Desk {
        Desk {
            mcdu: enabled(&cfg["mcdu"]).then(|| start_mcdu(&cfg["mcdu"])),
            ufc: enabled(&cfg["ufc"]).then(|| start_ufc(&cfg["ufc"])),
            ecam: enabled(&cfg["ecam"]).then(|| start_ecam(&cfg["ecam"])),
            fcu: fcu_enabled(&cfg["fcu"]).then(|| start_fcu(&cfg["fcu"])),
            next: 0.0,
            save_at: None,
            mfd_levels: Vec::new(),
            mcdu_shown: None,
        }
    }

    pub fn update(&mut self, c: &mut Core) {
        let front = game_in_front(c);
        let mut sends = Vec::new();
        let mut changed = false;
        if let Some((m, ui)) = self.mcdu.as_mut() {
            for e in m.poll() {
                changed = true;
                if let mcdu::Event::Key(n, down) = e {
                    for d in ui.on_key(c, n, down, front) {
                        match d {
                            mcdu_pages::Do::Send(combo) => sends.push(("MCDU", combo)),
                            mcdu_pages::Do::Brightness(_) => self.save_at = Some(c.t + SAVE_AFTER_S),
                        }
                    }
                }
            }
        }
        let mut for_mcdu = Vec::new();
        if let Some((u, ui)) = self.ufc.as_mut() {
            for e in u.poll() {
                changed = true;
                match e {
                    ufc::Event::Key(n, down) => {
                        if let Some(combo) = ui.on_key(n, down, front) {
                            sends.push(("UFC", combo));
                        }
                    }
                    ufc::Event::Axis(axis, at) => {
                        log::debug!("UFC axis {axis} at {:.0}%", at * 100.0);
                        if let Some((job, level)) = ui.on_axis(axis, at) {
                            let job = job.to_string();
                            match job.as_str() {
                                "glass" => ui.lamps.glass = level,
                                "key_lights" => ui.lamps.panel = level,
                                "hud_lights" => ui.lamps.hud = level,
                                "backlights" => (ui.lamps.panel, ui.lamps.hud) = (level, level),
                                "mfd_screens" | "mfd_lights" => self.mfd_levels.push((job, level as f64 / 255.0)),
                                _ => for_mcdu.push((job, level)),
                            }
                            self.save_at = Some(c.t + SAVE_AFTER_S);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some((e, ui)) = self.ecam.as_mut() {
            for ev in e.poll() {
                changed = true;
                if let ecam::Event::Key(n, down) = ev {
                    if let Some(combo) = ui.on_key(n, down, front) {
                        sends.push(("ECAM", combo));
                    }
                }
            }
        }
        if let Some((f, ui)) = self.fcu.as_mut() {
            for ev in f.poll() {
                changed = true;
                if let fcu::Event::Key(n, down) = ev {
                    if let Some(combo) = ui.on_key(n, down, front) {
                        sends.push(("FCU", combo));
                    }
                }
            }
        }
        if let Some((_, ui)) = self.mcdu.as_mut() {
            for (job, level) in for_mcdu {
                match job.as_str() {
                    "mcdu_screen" => ui.screen_level = level,
                    "mcdu_keys" => ui.key_level = level,
                    _ => {}
                }
            }
        }
        if self.save_at.is_some_and(|t| c.t >= t) {
            self.keep_levels(c);
            c.save_config();
        }
        if changed || c.t >= self.next {
            self.next = c.t + EVERY_S;
            if let Some((m, ui)) = self.mcdu.as_mut() {
                let screen = ui.screen(c);
                let lit = ui.indicators(c);
                m.show(&screen);
                m.set_lamps(ui.key_level, ui.screen_level, ui.marker_level, &lit);
                if self.mcdu_shown.as_ref().map(|(s, l)| (s, l)) != Some((&screen, &lit)) {
                    self.mcdu_shown = Some((screen, lit));
                }
            }
            if let Some((u, ui)) = self.ufc.as_ref() {
                u.show(&ui.glass(c, front));
                u.set_lamps(ui.lamps.clone());
            }
            if self.ecam.is_some() || self.fcu.is_some() {
                let signals = crate::signals::star_citizen(c, front);
                if let Some((e, ui)) = self.ecam.as_ref() {
                    e.set_lamps(&ui.lamps_from(&signals));
                }
                if let Some((f, ui)) = self.fcu.as_ref() {
                    let (glass, lamps) = ui.now(&signals);
                    f.show(&glass, &lamps);
                }
            }
        }
        for (who, combo) in sends {
            match crate::keys::parse(&combo) {
                Ok(keys) => c.keys.send(&keys),
                Err(e) => log::warn!("{who}: can't send {combo:?}: {e}"),
            }
        }
    }

    /// Put the levels set by hand into config.json's settings (not saved here), so they're kept and the editor shows them.
    fn keep_levels(&mut self, c: &mut Core) {
        if self.save_at.take().is_none() {
            return;
        }
        if let Some((_, ui)) = self.mcdu.as_ref() {
            c.cfg["mcdu"]["brightness"] = json!(level_pct(ui.screen_level));
            c.cfg["mcdu"]["key_lights"] = json!(level_pct(ui.key_level));
        }
        if let Some((_, ui)) = self.ufc.as_ref() {
            c.cfg["ufc"]["brightness"] = json!(level_pct(ui.lamps.glass));
            c.cfg["ufc"]["key_lights"] = json!(level_pct(ui.lamps.panel));
            c.cfg["ufc"]["hud_lights"] = json!(level_pct(ui.lamps.hud));
        }
    }

    pub fn close(&mut self) {
        if let Some((m, _)) = self.mcdu.as_mut() {
            m.close(3.0);
        }
        if let Some((u, _)) = self.ufc.as_mut() {
            u.close(2.0);
        }
        if let Some((e, _)) = self.ecam.as_mut() {
            e.close(2.0);
        }
        if let Some((f, _)) = self.fcu.as_mut() {
            f.close(2.0);
        }
    }

    /// For the editor's Settings tab.
    pub fn state(&self, c: &Core) -> Json {
        let mc = &c.cfg["mcdu"];
        let pretty = |combo: &str| crate::panel::pretty(combo);
        let mcdu = match &self.mcdu {
            Some((m, ui)) => json!({
                "enabled": true, "connected": m.connected(), "problem": m.problem(),
                "brightness": level_pct(ui.screen_level), "key_lights": level_pct(ui.key_level), "indicators": level_pct(ui.marker_level),
                "page": mc["page"].as_str().unwrap_or("menu"), "showing": format!("{:?}", ui.page).to_lowercase(),
                "keys": ui.binds().iter().map(|(n, combo)| json!([mcdu::key_name(*n), combo, pretty(combo)])).collect::<Vec<_>>(),
                "last_key": ui.last_key().map(mcdu::key_name),
                "screen": self.mcdu_shown.as_ref().map(|(s, _)| s.for_editor()),
                "lit": self.mcdu_shown.as_ref().map(|(_, lit)| mcdu::INDICATORS.iter().filter(|(_, i)| lit.contains(i)).map(|(n, _)| *n).collect::<Vec<_>>()).unwrap_or_default(),
            }),
            None => json!({"enabled": false}),
        };
        let signals = crate::signals::star_citizen(c, game_in_front(c));
        let pack = crate::games::star_citizen();
        let ufc = match &self.ufc {
            Some((u, ui)) => json!({
                "enabled": true, "connected": u.connected(),
                "brightness": level_pct(ui.lamps.glass), "key_lights": level_pct(ui.lamps.panel), "hud_lights": level_pct(ui.lamps.hud),
                "windows": ufc_windows(ui, &signals),
                "keys": ui.binds.iter().map(|(n, combo)| json!([n.to_string(), combo, pretty(combo)])).collect::<Vec<_>>(),
                "last_button": ui.last_button,
                "knobs": ufc_pages::KNOBS.iter().zip(ui.knobs.iter()).map(|(k, job)| json!([k.1, k.2, job])).collect::<Vec<_>>(),
            }),
            None => json!({"enabled": false}),
        };
        let ecam = match &self.ecam {
            Some((e, ui)) => json!({
                "enabled": true, "connected": e.connected(),
                "backlight": level_pct(ui.backlight), "lamp_level": level_pct(ui.level),
                "lamps": ecam::lamp_keys().filter_map(|(n, id, label, _)| {
                    let b = ui.binding(id)?;
                    Some(json!({"key": id, "button": n, "title": label, "choice": b.choice, "lit": b.lit,
                        "on": b.lit(&signals), "error": b.error, "unknown": b.unknown_signals()}))
                }).collect::<Vec<_>>(),
                "keys": ui.binds.iter().map(|(n, combo)| json!([n.to_string(), combo, pretty(combo)])).collect::<Vec<_>>(),
                "last_key": ui.last_key,
            }),
            None => json!({"enabled": false}),
        };
        let fcu = match &self.fcu {
            Some((f, ui)) => {
                let (glass, _) = ui.now(&signals);
                let (name, efis) = f.connected().map_or((None, [false, false]), |(n, e)| (Some(n), e));
                json!({
                    "enabled": true, "connected": name, "efis": efis,
                    "backlight": level_pct(ui.levels.backlight), "brightness": level_pct(ui.levels.glass),
                    "lamp_level": level_pct(ui.levels.level),
                    "windows": fcu::WINDOWS.iter().zip(&ui.windows).map(|((key, title, places), b)| {
                        let shows = match *key {
                            "spd" => glass.spd.clone(), "hdg" => glass.hdg.clone(), "alt" => glass.alt.clone(),
                            "vs" => format!("{}{}", match glass.vs_sign { Some(true) => "+", Some(false) => "-", None => "" }, glass.vs),
                            "baro_l" => glass.baro[0].clone(), _ => glass.baro[1].clone(),
                        };
                        json!({"key": key, "title": title, "places": places, "choice": b.choice, "value": b.value,
                            "shows": shows, "dot": *key == "spd" && glass.spd_dot,
                            "error": b.error, "unknown": b.unknown_signals()})
                    }).collect::<Vec<_>>(),
                    "lamps": fcu::LAMPS.iter().zip(&ui.lamps).map(|((_, _, id, title), b)| json!({
                        "key": id, "title": title, "choice": b.choice, "lit": b.lit, "on": b.lit(&signals),
                        "error": b.error, "unknown": b.unknown_signals()})).collect::<Vec<_>>(),
                    "keys": ui.binds.iter().map(|(n, combo)| json!([n.to_string(), combo, pretty(combo)])).collect::<Vec<_>>(),
                    "last_key": ui.last_key,
                })
            }
            None => json!({"enabled": false}),
        };
        json!({
            "mcdu": mcdu, "ufc": ufc, "ecam": ecam, "fcu": fcu,
            "fcu_keys": fcu::KEYS.iter().map(|k| json!([k.0.to_string(), k.1])).collect::<Vec<_>>(),
            "fcu_numbers": choice_list(&pack.fcu_numbers, &signals),
            "fcu_lamp_choices": choice_list(&pack.fcu_lamps, &signals),
            "ecam_keys": ecam::KEYS.iter().map(|k| json!([k.0.to_string(), k.1, k.2, k.3.is_some()])).collect::<Vec<_>>(),
            "ecam_choices": choice_list(&pack.lamps, &signals),
            "mcdu_pages": pairs(&mcdu_pages::PAGES),
            "mcdu_key_names": mcdu::KEYS.to_vec(),
            "ufc_choices": {
                "scratchpad": choice_list(&pack.scratchpad, &signals),
                "options": choice_list(&pack.options, &signals),
                "comm": choice_list(&pack.comm, &signals),
            },
            "game": {"name": pack.name, "about": pack.about, "problems": pack.problems},
            "signals": signal_list(pack, &signals),
            "functions": crate::expr::FUNCTIONS.iter().map(|f| f.3).collect::<Vec<_>>(),
            "ufc_knob_jobs": pairs(&ufc_pages::KNOB_JOBS),
            "ufc_buttons": ufc_pages::BUTTONS.iter().map(|(n, _)| json!([n.to_string(), ufc_pages::button_title(*n)])).collect::<Vec<_>>(),
            "levels": [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        })
    }

    /// A setting from the Settings tab: "mcdu:brightness=80", "ufc:option3=gear", "mcdu:bind=LSK1R=lalt+n" (an empty
    /// combo unbinds). Checked here; saved to config.json. False if it isn't one.
    pub fn command(&mut self, c: &mut Core, panel: &str, value: &str) -> bool {
        let Some((key, v)) = value.split_once('=') else { return false };
        let pct = || v.parse::<i64>().ok().filter(|n| (0..=100).contains(n));
        let on_off = || match v {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        };
        let combo_ok = |combo: &str| combo.trim().is_empty() || crate::keys::parse(combo).is_ok();
        // a knob turned a moment ago isn't saved yet: keep it, or reloading the settings below would undo it
        self.keep_levels(c);
        let cfg = &mut c.cfg[panel];
        if !cfg.is_object() {
            *cfg = json!({});
        }
        match (panel, key) {
            ("mcdu" | "ufc" | "ecam" | "fcu", "enabled") => {
                let Some(on) = on_off() else { return false };
                cfg["enabled"] = json!(on);
            }
            ("mcdu", "brightness" | "key_lights" | "indicators")
            | ("ufc", "brightness" | "key_lights" | "hud_lights")
            | ("ecam", "backlight" | "lamp_level")
            | ("fcu", "backlight" | "brightness" | "lamp_level") => {
                let Some(n) = pct() else { return false };
                cfg[key] = json!(n);
            }
            ("mcdu", "page") if mcdu_pages::PAGES.iter().any(|p| p.0 == v) => cfg["page"] = json!(v),
            (
                "ufc",
                k @ ("scratchpad" | "comm1" | "comm2" | "option1" | "option2" | "option3" | "option4" | "option5"),
            ) => {
                let Some(&(_, _, letters, window)) = ufc_pages::windows().iter().find(|w| w.0 == k) else {
                    return false;
                };
                let letters_key = if k == "scratchpad" { "label" } else { "text" };
                let binding = match serde_json::from_str::<Json>(v) {
                    Ok(o) if o.is_object() => {
                        let fits = |key: &str| {
                            o[key].is_null()
                                || o[key].as_str().is_some_and(|t| t.chars().count() <= ufc_pages::MAX_BINDING)
                        };
                        if !fits("value") || !fits("lit") || !fits("label") || !fits("text") {
                            return false;
                        }
                        ufc_pages::Binding::from_cfg(&o, window, "none", letters)
                    }
                    _ if window.choice(v).is_some() => ufc_pages::Binding::from_cfg(&json!(v), window, "none", letters),
                    _ => return false,
                };
                let saved = binding.to_cfg(letters_key);
                match k.strip_prefix("option") {
                    Some(n) => {
                        let i = n.parse::<usize>().unwrap_or(1) - 1;
                        let current = UfcUi::new(cfg).options;
                        let mut list: Vec<Json> = current.iter().map(|b| b.to_cfg("text")).collect();
                        list[i] = saved;
                        cfg["options"] = json!(list);
                    }
                    None => cfg[k] = saved,
                }
            }
            ("ecam", k) if k.starts_with("lamp_") => {
                let id = &k[5..];
                if !ecam::lamp_keys().any(|l| l.1 == id) {
                    return false;
                }
                let pack = crate::games::star_citizen();
                let saved = match serde_json::from_str::<Json>(v) {
                    Ok(o) if o.is_object() => {
                        if o["lit"].as_str().is_none_or(|t| t.chars().count() > ufc_pages::MAX_BINDING) {
                            return false;
                        }
                        json!({"lit": o["lit"]})
                    }
                    _ if pack.lamps.choice(v).is_some() => json!(v),
                    _ => return false,
                };
                if !cfg["lamps"].is_object() {
                    cfg["lamps"] = json!({});
                }
                cfg["lamps"][id] = saved;
            }
            ("fcu", k) if fcu::WINDOWS.iter().any(|w| w.0 == k) => {
                let pack = crate::games::star_citizen();
                cfg[k] = match serde_json::from_str::<Json>(v) {
                    Ok(o) if o.is_object() => {
                        if o["value"].as_str().is_none_or(|t| t.chars().count() > ufc_pages::MAX_BINDING) {
                            return false;
                        }
                        json!({"value": o["value"]})
                    }
                    _ if pack.fcu_numbers.choice(v).is_some() => json!(v),
                    _ => return false,
                };
            }
            ("fcu", k) if k.starts_with("lamp_") => {
                let id = &k[5..];
                if !fcu::LAMPS.iter().any(|l| l.2 == id) {
                    return false;
                }
                let pack = crate::games::star_citizen();
                let saved = match serde_json::from_str::<Json>(v) {
                    Ok(o) if o.is_object() => {
                        if o["lit"].as_str().is_none_or(|t| t.chars().count() > ufc_pages::MAX_BINDING) {
                            return false;
                        }
                        json!({"lit": o["lit"]})
                    }
                    _ if pack.fcu_lamps.choice(v).is_some() => json!(v),
                    _ => return false,
                };
                if !cfg["lamps"].is_object() {
                    cfg["lamps"] = json!({});
                }
                cfg["lamps"][id] = saved;
            }
            ("ufc", k) if k.starts_with("knob_") => {
                let id = &k[5..];
                if !ufc_pages::KNOBS.iter().any(|n| n.1 == id) || !ufc_pages::KNOB_JOBS.iter().any(|j| j.0 == v) {
                    return false;
                }
                if !cfg["knobs"].is_object() {
                    cfg["knobs"] = json!({});
                }
                cfg["knobs"][id] = json!(v);
            }
            (_, "bind") => {
                let Some((name, combo)) = v.split_once('=') else { return false };
                let id = match panel {
                    "mcdu" => match mcdu::key_number(name) {
                        Some(n) => mcdu::key_name(n).to_string(),
                        None => return false,
                    },
                    "fcu" => match name.trim().parse::<u16>() {
                        Ok(n) if fcu::KEYS.iter().any(|k| k.0 == n) => n.to_string(),
                        _ => return false,
                    },
                    "ecam" => match name.trim().parse::<u16>() {
                        Ok(n) if ecam::KEYS.iter().any(|k| k.0 == n) => n.to_string(),
                        _ => return false,
                    },
                    _ => match name.trim().parse::<u16>() {
                        Ok(n) if (1..=128).contains(&n) => n.to_string(),
                        _ => return false,
                    },
                };
                if !combo_ok(combo) {
                    return false;
                }
                if !cfg["keys"].is_object() {
                    cfg["keys"] = json!({});
                }
                if combo.trim().is_empty() {
                    if let Some(o) = cfg["keys"].as_object_mut() {
                        o.remove(&id);
                    }
                } else {
                    cfg["keys"][&id] = json!(combo.trim().to_lowercase());
                }
            }
            _ => return false,
        }
        c.save_config();
        self.apply(c, panel);
        true
    }

    /// Use the panel's settings as they are in config.json now, starting or stopping it as needed.
    fn apply(&mut self, c: &Core, panel: &str) {
        let cfg = &c.cfg[panel];
        match panel {
            "mcdu" => match (enabled(cfg), self.mcdu.as_mut()) {
                (true, Some((_, ui))) => ui.reload(cfg),
                (true, None) => self.mcdu = Some(start_mcdu(cfg)),
                (false, Some(_)) => {
                    if let Some((mut m, _)) = self.mcdu.take() {
                        m.close(3.0);
                    }
                }
                (false, None) => {}
            },
            "fcu" => match (fcu_enabled(cfg), self.fcu.as_mut()) {
                (true, Some((_, ui))) => {
                    let last = ui.last_key;
                    *ui = FcuUi::new(cfg);
                    ui.last_key = last;
                }
                (true, None) => self.fcu = Some(start_fcu(cfg)),
                (false, Some(_)) => {
                    if let Some((mut f, _)) = self.fcu.take() {
                        f.close(2.0);
                    }
                }
                (false, None) => {}
            },
            "ecam" => match (enabled(cfg), self.ecam.as_mut()) {
                (true, Some((_, ui))) => {
                    let last = ui.last_key;
                    *ui = EcamUi::new(cfg);
                    ui.last_key = last;
                }
                (true, None) => self.ecam = Some(start_ecam(cfg)),
                (false, Some(_)) => {
                    if let Some((mut e, _)) = self.ecam.take() {
                        e.close(2.0);
                    }
                }
                (false, None) => {}
            },
            _ => match (enabled(cfg), self.ufc.as_mut()) {
                (true, Some((_, ui))) => {
                    let last = ui.last_button;
                    *ui = UfcUi::new(cfg);
                    ui.last_button = last;
                }
                (true, None) => self.ufc = Some(start_ufc(cfg)),
                (false, Some(_)) => {
                    if let Some((mut u, _)) = self.ufc.take() {
                        u.close(2.0);
                    }
                }
                (false, None) => {}
            },
        }
        self.next = 0.0;
    }
}
