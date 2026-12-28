//! Configuration (config.json, user-editable) and runtime state (state.json).
use crate::util::{self, is_num, Json, Obj};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

pub fn config_path() -> PathBuf {
    util::data().join("config.json")
}

/// Dict keys whose value from config.json replaces the default wholesale instead of being merged into it.
pub const REPLACE_KEYS: [&str; 2] = ["buttons", "axes"];

pub fn defaults() -> &'static Json {
    static D: OnceLock<Json> = OnceLock::new();
    D.get_or_init(|| {
        json!({
            "display": {
                "monitor": "auto",
                "viewport": [6, 264, 756],
                "fps": 30,
                "glow": 1.0,
                "topmost": true,
                "no_activate": true,
                "font": "consolas,lucidaconsole,couriernew",
                "clock": "12h"
            },
            "osb": {"row": [0.1752, 0.83], "col": [0.196, 0.856], "inset": 34, "font_size": 24},
            "brightness": {
                "steps": 20, "day": [0.35, 1.0], "axis_off_threshold": 0.03, "knob_turns_off": false,
                "knob_accel": 3, "popup": true
            },
            "power": {"auto": true, "down_on_close": true, "off_after_min": 1, "wake_min": 1},
            "alert_lights": {"flash": 50},
            "alerts": {"hit": "strike", "missile": "spin"},
            "eject": {"signal_lost": true},
            "auto_panels": {"enabled": true},
            "ship_colors": {"enabled": true},
            "effects": {"dim": true, "link": true, "ship_power": true, "death": true, "link_style": "plate"},
            "mcdu": {"enabled": true, "page": "menu", "brightness": 90, "key_lights": 60, "indicators": 80, "keys": {}},
            "ufc": {"enabled": true, "brightness": 80, "key_lights": 60, "hud_lights": 60, "scratchpad": "speed",
                    "options": ["gear", "lights", "doors", "quantum", "link"], "comm1": "cautions", "comm2": "warnings", "keys": {}},
            "ships": {"enabled": true, "update": true},
            "updates": {"check": true},
            "sounds": {"style": "tick", "volume": 50},
            "startup_animation": {"enabled": true, "wake_delay_s": 1.5},
            "device": {"vid": "4098", "pid": "BEE0", "name_contains": ["MFD"]},
            "controls": {
                "mapped": true,
                "buttons": {
                    "1": "osb1", "2": "inner1", "3": "osb2", "4": "inner2", "5": "osb3", "6": "inner3",
                    "7": "osb4", "8": "inner4", "9": "osb5", "10": "gain_up", "11": "gain_down", "12": "osb20",
                    "13": "inner16", "14": "osb19", "15": "inner15", "16": "osb18", "17": "inner14", "18": "osb17",
                    "19": "inner13", "20": "osb16", "21": "cont_down", "22": "cont_up", "23": "osb15", "24": "inner12",
                    "25": "osb14", "26": "inner11", "27": "osb13", "28": "inner10", "29": "osb12", "30": "inner9",
                    "31": "osb11", "32": "sym_down", "33": "sym_up", "34": "osb10", "35": "inner8", "36": "osb9",
                    "37": "inner7", "38": "osb8", "39": "inner6", "40": "osb7", "41": "inner5", "42": "osb6",
                    "43": "mode_day", "44": "mode_ngt", "45": "profile_3", "46": "profile_2", "47": "profile_1",
                    "48": "brt_push", "49": "brt_down", "50": "brt_up"
                },
                "axes": {}
            },
            "sc_keys": {"send_to": "StarCitizen.exe", "hold_ms": 60, "max_hold_s": 2.0, "choose_s": 1.0, "buttons": {}},
            "hangar": {"enabled": true, "update": true, "refresh_hours": 6, "closing_soon_min": 30},
            "gamelog": {"enabled": true, "path": ""},
            "telemetry": {"enabled": true, "address": "127.0.0.1:2942", "passphrase": ""},
            "ship_page": {
                "assist_defaults": {"ESP": true, "GSAFE": false, "LIMIT": false},
                "groups": [],
                "widgets": null,
                "name": "",
                "view": null
            },
            "style": {},
            "profiles": {
                "1": {"name": "FLT", "home": "SHIP"},
                "2": {"name": "SYS", "home": "SYS"},
                "3": {"name": "SUPT", "home": "MENU"}
            },
            "colors": {
                "fg": [240, 244, 248],
                "info": [172, 182, 194],
                "dim": [108, 118, 130],
                "accent": [120, 205, 240],
                "warn": [255, 196, 60],
                "missile": [255, 130, 20],
                "alert": [255, 82, 66],
                "prompt": [222, 160, 255]
            }
        })
    })
}

/// Is this the kind of thing this setting holds? Only the kind is checked.
fn fits(default: &Json, value: &Json) -> bool {
    match default {
        Value::Null => true,
        Value::Object(_) => value.is_object(),
        Value::Bool(_) => value.is_boolean(),
        Value::Number(_) => is_num(value),
        Value::String(_) => value.is_string() || value.is_i64() || value.is_u64(),
        Value::Array(d) => {
            if value.is_null() {
                return true;
            }
            let Some(v) = value.as_array() else { return false };
            if !d.is_empty() && d.iter().all(is_num) {
                return v.len() == d.len() && v.iter().all(is_num);
            }
            true
        }
    }
}

pub fn merge(base: &Json, over: &Json) -> Json {
    let mut out = base.clone();
    if let (Some(o), Some(ov)) = (out.as_object_mut(), over.as_object()) {
        for (k, v) in ov {
            let replace = REPLACE_KEYS.contains(&k.as_str());
            match o.get(k) {
                Some(cur) if !replace && v.is_object() && cur.is_object() => {
                    let m = merge(cur, v);
                    o.insert(k.clone(), m);
                }
                _ => {
                    o.insert(k.clone(), v.clone());
                }
            }
        }
    }
    out
}

fn usable(user: &Obj, base: &Json, where_: &str) -> Obj {
    let mut out = Obj::new();
    for (k, v) in user {
        let name = format!("{where_}{k}");
        let replace = REPLACE_KEYS.contains(&k.as_str());
        let bk = base.get(k);
        if bk.map(|d| !fits(d, v)).unwrap_or(false) || (replace && !v.is_object()) {
            log::warn!("config.json: {name} isn't the kind of setting it should be, so its default is used");
        } else if v.is_object() && bk.map(|d| d.is_object()).unwrap_or(false) && !replace {
            out.insert(k.clone(), Value::Object(usable(v.as_object().unwrap(), bk.unwrap(), &format!("{name}."))));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// Every setting: what a settings file has, and the default for anything it doesn't have or that can't be used.
pub fn with_defaults(user: &Json) -> Json {
    let u = match user.as_object() {
        Some(o) => Value::Object(usable(o, defaults(), "")),
        None => util::obj(),
    };
    let mut cfg = merge(defaults(), &u);
    let controls = cfg["controls"].as_object_mut().unwrap();
    if let Some(Value::Object(bt)) = controls.get_mut("buttons") {
        bt.retain(|_, v| v.is_string());
    }
    if let Some(Value::Object(ax)) = controls.get_mut("axes") {
        ax.retain(|_, v| v.is_object());
    }
    cfg
}

/// What's in config.json, or {} if there isn't one. A damaged file is kept as config.broken.json.
fn read_user(folder: &std::path::Path) -> std::io::Result<Json> {
    let path = folder.join("config.json");
    let raw = match util::retry(&util::RETRY_S, || std::fs::read(&path)) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(util::obj()),
        Err(e) => {
            log::error!("config.json couldn't be opened ({e}), so nothing was changed. Close whatever is using it, then start again");
            return Err(e);
        }
    };
    let parsed: Result<Json, String> = std::str::from_utf8(&raw)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Json>(t.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()))
        .and_then(|v| if v.is_object() { Ok(v) } else { Err("it isn't a set of settings".into()) });
    match parsed {
        Ok(v) => Ok(v),
        Err(e) => {
            let mut bad = path.with_file_name("config.broken.json");
            let mut n = 1;
            while bad.exists() {
                n += 1;
                bad = path.with_file_name(format!("config.broken {n}.json"));
            }
            let _ = util::retry(&util::RETRY_S, || std::fs::rename(&path, &bad));
            log::error!(
                "config.json unreadable ({e}); moved to {} and using defaults",
                bad.file_name().unwrap().to_string_lossy()
            );
            Ok(util::obj())
        }
    }
}

/// The settings in this folder's config.json (each MFD has its own folder).
pub fn load_config_in(folder: &std::path::Path, write_back: bool) -> std::io::Result<Json> {
    let user = read_user(folder)?;
    let mut cfg = with_defaults(&user);
    // v0.1 had a single "spread" (pitch between buttons); turn it into end positions
    let spread = cfg["osb"].as_object_mut().unwrap().remove("spread");
    if let Some(sp) = spread.as_ref().and_then(|v| v.as_f64()) {
        if util::at(&user, &["osb", "row"]).is_null() {
            let r = |x: f64| (x * 10000.0).round() / 10000.0;
            let ends = json!([r(0.5 - 2.0 * sp), r(0.5 + 2.0 * sp)]);
            cfg["osb"]["row"] = ends.clone();
            cfg["osb"]["col"] = ends;
        }
    }
    if write_back {
        save_config_in(folder, &cfg);
    }
    Ok(cfg)
}

/// These belong to the panel, which has its own file, so they aren't saved here as well.
pub const PANEL_PARTS: [&[&str]; 7] = [
    &["sc_keys", "buttons"],
    &["ship_page", "groups"],
    &["ship_page", "widgets"],
    &["ship_page", "name"],
    &["ship_page", "view"],
    &["colors"],
    &["style"],
];

pub fn save_config_in(folder: &std::path::Path, cfg: &Json) -> bool {
    let mut out = cfg.clone();
    for path in PANEL_PARTS {
        let (last, parents) = path.split_last().unwrap();
        let mut part = Some(&mut out);
        for name in parents {
            part = part.and_then(|p| p.get_mut(*name));
        }
        if let Some(o) = part.and_then(|p| p.as_object_mut()) {
            o.remove(*last);
        }
    }
    match util::write_json(&folder.join("config.json"), &out) {
        Ok(()) => true,
        Err(e) => {
            log::error!("config.json couldn't be saved: {e}");
            false
        }
    }
}

/// The state.json in this folder (each MFD has its own).
pub fn load_state_in(folder: &std::path::Path) -> Json {
    match util::read_json(&folder.join("state.json")) {
        Some(v) if v.is_object() => v,
        _ => util::obj(),
    }
}

/// The switch position the app was on last time: 1, 2 or 3.
pub fn switch_position(state: &Json) -> u8 {
    match state.get("profile") {
        None => 1,
        Some(Value::Number(n)) => match n.as_i64() {
            Some(x @ 1..=3) => x as u8,
            _ => 1,
        },
        Some(Value::String(s)) => match s.as_str() {
            "1" => 1,
            "2" => 2,
            "3" => 3,
            _ => 1,
        },
        _ => 1,
    }
}

pub fn save_state_in(folder: &std::path::Path, state: &Json) {
    if let Err(e) = util::write_json(&folder.join("state.json"), state) {
        log::warn!("could not save state: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_kinds_use_defaults() {
        let cfg = with_defaults(&json!({"display": {"fps": "fast", "monitor": 2}, "osb": {"row": [1]}, "extra": 5}));
        assert_eq!(cfg["display"]["fps"], json!(30));
        assert_eq!(cfg["display"]["monitor"], json!(2));
        assert_eq!(cfg["osb"]["row"], json!([0.1752, 0.83]));
        assert_eq!(cfg["extra"], json!(5));
    }

    #[test]
    fn buttons_replace() {
        let cfg = with_defaults(&json!({"controls": {"buttons": {"1": "osb5", "2": 7}}}));
        assert_eq!(cfg["controls"]["buttons"], json!({"1": "osb5"}));
    }
}
