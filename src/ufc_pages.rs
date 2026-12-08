//! What the UFC's glass shows, and what its buttons do. Each window is a binding (see expr.rs): one of the game pack's
//! choices by its id ("speed", "gear", "power:SHLD"), or the user's own, set in config.json "ufc" or the editor. The
//! scratchpad shows two letters and a value right aligned on seven digits, each option window four letters with its
//! ":" cue lit while its binding is on, each COMM window a count from 0 to 20. A button can send a Star Citizen
//! keybind, as the MCDU's keys can.
use crate::core::Core;
use crate::expr::{self, Expr};
use crate::games::{self, Window};
use crate::signals::{Signals, Value};
use crate::ufc::{Glass, Lamps};
use crate::util::Json;
use serde_json::json;
use std::collections::BTreeMap;

/// The longest binding the user may write for a UFC window.
pub const MAX_BINDING: usize = 200;

/// The UFC's windows: (config key, editor title, letters it shows, its pack choices).
pub fn windows() -> [(&'static str, &'static str, usize, &'static Window); 8] {
    let p = games::star_citizen();
    [
        ("scratchpad", "Scratchpad", 2, &p.scratchpad),
        ("option1", "Option 1", 4, &p.options),
        ("option2", "Option 2", 4, &p.options),
        ("option3", "Option 3", 4, &p.options),
        ("option4", "Option 4", 4, &p.options),
        ("option5", "Option 5", 4, &p.options),
        ("comm1", "COMM 1", 0, &p.comm),
        ("comm2", "COMM 2", 0, &p.comm),
    ]
}

/// What one window shows: a pack choice, or the user's own ("custom").
#[derive(Clone, Debug, Default)]
pub struct Binding {
    /// the choice's id, or "custom"
    pub choice: String,
    /// its letters
    pub text: String,
    /// what it shows, and when its light is on, as written ("" for nothing)
    pub value: String,
    pub lit: String,
    value_e: Option<Expr>,
    lit_e: Option<Expr>,
    /// what's wrong with it, in words
    pub error: Option<String>,
}

impl Binding {
    fn compile(choice: &str, text: &str, value: &str, lit: &str) -> Binding {
        let mut error = None;
        let mut read = |src: &str, what: &str| -> Option<Expr> {
            if src.trim().is_empty() {
                return None;
            }
            match expr::parse(src) {
                Ok(e) => Some(e),
                Err(e) => {
                    error.get_or_insert(format!("{what}: {e}"));
                    None
                }
            }
        };
        let value_e = read(value, "what it shows");
        let lit_e = read(lit, "when it's lit");
        Binding {
            choice: choice.into(),
            text: text.into(),
            value: value.into(),
            lit: lit.into(),
            value_e,
            lit_e,
            error,
        }
    }

    /// From config.json: a choice's id, or {"label"/"text", "value", "lit"} for one's own. An id the pack doesn't have
    /// falls back to the window's default.
    pub fn from_cfg(v: &Json, w: &Window, default: &str, letters: usize) -> Binding {
        if v.is_object() {
            let text = v["label"].as_str().or(v["text"].as_str()).unwrap_or("");
            let text: String = text.trim().chars().take(letters).collect::<String>().to_uppercase();
            let cut = |k: &str| v[k].as_str().unwrap_or("").chars().take(MAX_BINDING).collect::<String>();
            return Binding::compile("custom", &text, &cut("value"), &cut("lit"));
        }
        let c = v.as_str().and_then(|id| w.choice(id)).or_else(|| w.choice(default)).unwrap_or_default();
        Binding::compile(&c.id, &c.text, &c.value, &c.lit)
    }

    /// As config.json keeps it.
    pub fn to_cfg(&self, letters_key: &str) -> Json {
        if self.choice == "custom" {
            json!({letters_key: self.text, "value": self.value, "lit": self.lit})
        } else {
            json!(self.choice)
        }
    }

    /// What it shows now: None when it reads a signal that's missing.
    pub fn value(&self, s: &Signals) -> Option<Value> {
        self.value_e.as_ref()?.eval(s)
    }

    pub fn lit(&self, s: &Signals) -> bool {
        self.lit_e.as_ref().and_then(|e| e.eval(s)).is_some_and(|v| v.truthy())
    }

    /// Signals it reads that the pack doesn't know: likely a typo.
    pub fn unknown_signals(&self) -> Vec<String> {
        let mut n = Vec::new();
        for e in [&self.value_e, &self.lit_e].into_iter().flatten() {
            e.names(&mut n);
        }
        n.retain(|n| !games::star_citizen().knows(n));
        n.dedup();
        n
    }

    fn shows_something(&self) -> bool {
        self.value_e.is_some()
    }
}

/// The UFC 2 and HUD panel's controls, as Windows numbers their buttons (checked on the hardware, 2026-12-08). Star
/// Citizen binds them by these numbers, so both are shown. Switches give one button per position, down while it's
/// there; HDG and CRS spring back to their middle. The knobs (volume, brightness, the HUD's four) are axes, not buttons.
pub const BUTTONS: [(u16, &str); 54] = [
    (14, "Option 1"),
    (15, "Option 2"),
    (16, "Option 3"),
    (17, "Option 4"),
    (18, "Option 5"),
    (2, "Key 1"),
    (3, "Key 2"),
    (4, "Key 3"),
    (5, "Key 4"),
    (6, "Key 5"),
    (7, "Key 6"),
    (8, "Key 7"),
    (9, "Key 8"),
    (10, "Key 9"),
    (12, "Key 0"),
    (11, "CLR"),
    (13, "ENT"),
    (20, "A/P"),
    (21, "IFF"),
    (22, "TCN"),
    (23, "ILS"),
    (24, "D/L"),
    (25, "BCN"),
    (26, "ON/OFF"),
    (1, "I/P"),
    (19, "EMCON"),
    (39, "ADF 1"),
    (40, "ADF OFF"),
    (41, "ADF 2"),
    (27, "COMM 1 knob left"),
    (28, "COMM 1 knob right"),
    (29, "COMM 1 knob push"),
    (30, "COMM 2 knob left"),
    (31, "COMM 2 knob right"),
    (32, "COMM 2 knob push"),
    (65, "HUD REJ NORM"),
    (66, "HUD REJ 1"),
    (67, "HUD REJ 2"),
    (68, "HUD DAY"),
    (69, "HUD NIGHT"),
    (70, "HUD video W/B"),
    (71, "HUD video VID"),
    (72, "HUD video OFF"),
    (73, "HUD ALT BARO"),
    (74, "HUD ALT RDR"),
    (75, "HUD attitude INS"),
    (76, "HUD attitude AUTO"),
    (77, "HUD attitude STBY"),
    (80, "HUD HDG left"),
    (79, "HUD HDG middle"),
    (78, "HUD HDG right"),
    (83, "HUD CRS left"),
    (82, "HUD CRS middle"),
    (81, "HUD CRS right"),
];

/// "A/P · button 20", or "Button 33" for one with no name.
pub fn button_title(n: u16) -> String {
    match BUTTONS.iter().find(|b| b.0 == n) {
        Some((_, name)) => format!("{name} \u{b7} button {n}"),
        None => format!("Button {n}"),
    }
}

/// The knobs: (axis, id, name, what it does unless config.json "knobs" says otherwise). The axes are the joystick
/// report's, in Windows' order (checked on the hardware, 2026-12-08).
pub const KNOBS: [(usize, &str, &str, &str); 7] = [
    (5, "ufc_brt", "UFC BRT knob", "glass"),
    (0, "hud_sym_brt", "HUD SYM BRT knob", "backlights"),
    (1, "hud_black_lvl", "HUD BLK LVL knob", "none"),
    (2, "hud_balance", "HUD BAL knob", "none"),
    (7, "hud_aoa", "HUD AOA knob", "none"),
    (3, "comm1_vol", "COMM 1 volume knob", "none"),
    (4, "comm2_vol", "COMM 2 volume knob", "none"),
];

/// What a knob can set.
pub const KNOB_JOBS: [(&str, &str); 9] = [
    ("none", "Nothing"),
    ("glass", "UFC glass brightness"),
    ("key_lights", "UFC key lights"),
    ("hud_lights", "HUD panel lights"),
    ("backlights", "UFC key lights and HUD panel lights"),
    ("mcdu_screen", "MCDU screen brightness"),
    ("mcdu_keys", "MCDU key lights"),
    ("mfd_screens", "Every MFD's screen brightness"),
    ("mfd_lights", "Every MFD's button lights"),
];

pub struct UfcUi {
    pub scratchpad: Binding,
    pub options: [Binding; 5],
    pub comm: [Binding; 2],
    /// button number -> combo
    pub binds: BTreeMap<u16, String>,
    pub lamps: Lamps,
    pub last_button: Option<u16>,
    /// each knob's job, as KNOBS lists them
    pub knobs: [String; 7],
}

fn pct(cfg: &Json, key: &str, default: f64) -> u8 {
    (cfg[key].as_f64().unwrap_or(default).clamp(0.0, 100.0) * 2.55).round() as u8
}

impl UfcUi {
    pub fn new(cfg: &Json) -> UfcUi {
        let p = games::star_citizen();
        let options =
            std::array::from_fn(|i| Binding::from_cfg(&cfg["options"][i], &p.options, &p.options.default_at(i), 4));
        let comm = std::array::from_fn(|i| {
            Binding::from_cfg(&cfg[format!("comm{}", i + 1)], &p.comm, &p.comm.default_at(i), 0)
        });
        let mut binds = BTreeMap::new();
        for (k, v) in cfg["keys"].as_object().into_iter().flatten() {
            match (k.trim().parse::<u16>(), v.as_str()) {
                (Ok(n), Some(combo)) if (1..=128).contains(&n) && !combo.trim().is_empty() => {
                    binds.insert(n, combo.trim().to_string());
                }
                (Err(_), _) => log::warn!("UFC: config.json \"keys\" are button numbers, not {k:?}"),
                _ => {}
            }
        }
        UfcUi {
            scratchpad: Binding::from_cfg(&cfg["scratchpad"], &p.scratchpad, &p.scratchpad.default_at(0), 2),
            options,
            comm,
            binds,
            lamps: Lamps {
                glass: pct(cfg, "brightness", 80.0),
                panel: pct(cfg, "key_lights", 60.0),
                hud: pct(cfg, "hud_lights", 60.0),
            },
            last_button: None,
            knobs: std::array::from_fn(|i| {
                let jobs: Vec<&str> = KNOB_JOBS.iter().map(|j| j.0).collect();
                let v = cfg["knobs"][KNOBS[i].1].as_str().filter(|v| jobs.contains(v));
                v.unwrap_or(KNOBS[i].3).to_string()
            }),
        }
    }

    /// A knob was turned to `at` (0 to 1): what that sets, and to what (0 to 255). At the very bottom it's off.
    pub fn on_axis(&self, axis: usize, at: f64) -> Option<(&str, u8)> {
        let i = KNOBS.iter().position(|k| k.0 == axis)?;
        let job = self.knobs[i].as_str();
        let level = if at < 0.02 { 0 } else { (at * 255.0).round().clamp(1.0, 255.0) as u8 };
        (job != "none").then_some((job, level))
    }

    /// A button went down: its keybind, if it has one and the game is in front.
    pub fn on_key(&mut self, n: u16, down: bool, game_in_front: bool) -> Option<String> {
        if !down {
            return None;
        }
        self.last_button = Some(n);
        log::debug!("UFC {}", button_title(n));
        self.binds.get(&n).filter(|_| game_in_front).cloned()
    }

    /// The binding behind a window, by its config key.
    pub fn binding(&self, key: &str) -> Option<&Binding> {
        match key {
            "scratchpad" => Some(&self.scratchpad),
            "comm1" => Some(&self.comm[0]),
            "comm2" => Some(&self.comm[1]),
            k => self.options.get(k.strip_prefix("option")?.parse::<usize>().ok()?.checked_sub(1)?),
        }
    }

    pub fn glass(&self, c: &Core, game_in_front: bool) -> Glass {
        self.glass_from(&crate::signals::star_citizen(c, game_in_front))
    }

    pub fn glass_from(&self, s: &Signals) -> Glass {
        let mut g = Glass {
            mark: self.scratchpad.text.clone(),
            number: scratch_text(&self.scratchpad, s),
            ..Default::default()
        };
        for (i, b) in self.options.iter().enumerate() {
            g.options[i] = (option_text(b, s), b.lit(s));
        }
        for (i, b) in self.comm.iter().enumerate() {
            g.comm[i] = comm_count(b, s);
        }
        g
    }
}

/// The scratchpad's digits: "-" while what it reads is missing. A ":" or a space can't be shown, so they're left out
/// (a time shows as 1234).
pub fn scratch_text(b: &Binding, s: &Signals) -> String {
    if !b.shows_something() {
        return String::new();
    }
    match b.value(s) {
        Some(v) => v.text().chars().filter(|c| *c != ':' && !c.is_whitespace()).collect::<String>().to_uppercase(),
        None => "-".into(),
    }
}

/// An option window's letters: its own, or what its value says, when it has one.
pub fn option_text(b: &Binding, s: &Signals) -> String {
    match b.value(s) {
        Some(v) if b.shows_something() => v.text().to_uppercase().chars().take(4).collect(),
        _ => b.text.chars().take(4).collect(),
    }
}

/// A COMM window's count, 0 to 20; none while what it reads is missing.
pub fn comm_count(b: &Binding, s: &Signals) -> Option<u32> {
    let n = match b.value(s)? {
        Value::Num(n) => n,
        Value::Bool(on) => on as u8 as f64,
        Value::Text(t) => t.trim().parse().ok()?,
    };
    n.is_finite().then(|| n.round().clamp(0.0, 20.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knobs_do_their_job() {
        let ui = UfcUi::new(&serde_json::json!({"knobs": {"hud_balance": "mcdu_screen", "comm1_vol": "bogus"}}));
        assert_eq!(ui.on_axis(5, 1.0), Some(("glass", 255)));
        assert_eq!(ui.on_axis(5, 0.0), Some(("glass", 0)));
        assert_eq!(ui.on_axis(0, 0.5), Some(("backlights", 128)));
        assert_eq!(ui.on_axis(2, 0.5), Some(("mcdu_screen", 128)));
        assert_eq!(ui.on_axis(3, 0.5), None);
        assert_eq!(ui.on_axis(6, 0.5), None);
    }

    #[test]
    fn buttons_have_a_name_and_their_number() {
        assert_eq!(button_title(20), "A/P \u{b7} button 20");
        assert_eq!(button_title(33), "Button 33");
        let mut n: Vec<u16> = BUTTONS.iter().map(|b| b.0).collect();
        n.sort();
        n.dedup();
        assert_eq!(n.len(), BUTTONS.len(), "a button is named twice");
    }

    fn ids(ui: &UfcUi) -> Vec<String> {
        std::iter::once(&ui.scratchpad)
            .chain(ui.options.iter())
            .chain(ui.comm.iter())
            .map(|b| b.choice.clone())
            .collect()
    }

    #[test]
    fn choices_come_from_the_config_and_bad_ones_fall_back() {
        let cfg: Json = serde_json::json!({"scratchpad": "altitude", "options": ["vtol", "nonsense", "power:SHLD"], "comm1": "g", "keys": {"20": "n", "x": "m"}});
        let ui = UfcUi::new(&cfg);
        assert_eq!(ids(&ui), ["altitude", "vtol", "lights", "power:SHLD", "quantum", "link", "g", "warnings"]);
        assert_eq!(ui.options[2].text, "SHLD");
        assert_eq!(ui.binds.len(), 1);
        assert_eq!(
            ids(&UfcUi::new(&serde_json::json!({}))),
            ["speed", "gear", "lights", "doors", "quantum", "link", "cautions", "warnings"]
        );
    }

    fn live() -> Signals {
        let mut s = Signals::default();
        s.flag("game.live", Some(true));
        s.num("ship.speed", Some(212.6));
        s.text("ship.gear", Some("DEPLOYED"));
        s.flag("power.SHLD", Some(false));
        s.num("nav.time_to_go", Some(754.0));
        s.num("cautions", Some(3.0));
        s.num("warnings", Some(42.0));
        s.text("time.hhmm", Some("0905"));
        s
    }

    #[test]
    fn the_built_in_choices_show_what_they_did() {
        let ui = UfcUi::new(&serde_json::json!({}));
        let g = ui.glass_from(&live());
        assert_eq!((g.mark.as_str(), g.number.as_str()), ("SP", "213"));
        assert_eq!(g.options[0], ("GEAR".to_string(), true));
        assert_eq!(g.options[1], ("LITE".to_string(), false), "a missing signal leaves the light off");
        assert_eq!(g.options[4], ("LINK".to_string(), true));
        assert_eq!(g.comm, [Some(3), Some(20)]);
        // telemetry gone: numbers show "-", counts nothing
        let mut gone = Signals::default();
        gone.text("time.hhmm", Some("0905"));
        let g = ui.glass_from(&gone);
        assert_eq!(g.number, "-");
        assert_eq!(g.comm, [None, None]);
        let clock = UfcUi::new(&serde_json::json!({"scratchpad": "clock", "options": ["none"], "comm1": "none"}));
        let g = clock.glass_from(&gone);
        assert_eq!((g.mark.as_str(), g.number.as_str()), ("CL", "0905"));
        assert_eq!(g.options[0], (String::new(), false));
        assert_eq!(g.comm[0], None);
        let ttg = UfcUi::new(&serde_json::json!({"scratchpad": "time_to_go"}));
        assert_eq!(ttg.glass_from(&live()).number, "1234");
    }

    #[test]
    fn a_window_can_have_its_own_binding() {
        let cfg = serde_json::json!({
            "scratchpad": {"label": "tg", "value": "round(ship.speed) + cautions"},
            "options": [{"text": "shield", "lit": "not power.SHLD"}, {"text": "GR", "value": "left(ship.gear, 3)", "lit": "has(ship.gear)"}, {"text": "BAD", "lit": "round("}],
            "comm1": {"value": "cautions * 2"},
        });
        let ui = UfcUi::new(&cfg);
        assert_eq!(ui.scratchpad.choice, "custom");
        let g = ui.glass_from(&live());
        assert_eq!((g.mark.as_str(), g.number.as_str()), ("TG", "216"));
        assert_eq!(g.options[0], ("SHIE".to_string(), true));
        assert_eq!(g.options[1], ("DEP".to_string(), true));
        assert_eq!(g.options[2], ("BAD".to_string(), false));
        assert!(ui.options[2].error.as_deref().unwrap().contains("ends too soon"));
        assert_eq!(g.comm[0], Some(6));
        assert_eq!(
            ui.scratchpad.to_cfg("label"),
            serde_json::json!({"label": "TG", "value": "round(ship.speed) + cautions", "lit": ""})
        );
        assert_eq!(ui.options[3].to_cfg("text"), serde_json::json!("quantum"));
        let typo = UfcUi::new(&serde_json::json!({"scratchpad": {"value": "ship.sped + power.SHLD"}}));
        assert_eq!(typo.scratchpad.unknown_signals(), ["ship.sped"]);
    }
}
