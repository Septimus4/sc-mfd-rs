//! Executive hangar (PYAM) status, using the schedule published by exec.xyxyll.com (MIT licensed, by Xyxyll).
//! The timing constants live in the site's app.js, so this downloads it now and then and runs the same calculation.
use crate::util::{self, Json};
use regex_lite::Regex;
use serde_json::json;
use std::sync::{Arc, Condvar, Mutex};

const APP_JS_URL: &str = "https://exec.xyxyll.com/app.js";
const PAGE_URL: &str = "https://exec.xyxyll.com/";
const USER_AGENT: &str = "scmfd-hangar/1.0";

pub fn cache_path() -> std::path::PathBuf {
    util::data().join("hangar_cache.json")
}

pub fn builtin() -> Json {
    json!({
        "initial_open": "2026-11-12T15:01:40.977-04:00",
        "online_min": 65,
        "offline_min": 120,
        "drift_ms": 295,
        "online_until": [12.0 / 65.0, 24.0 / 65.0, 36.0 / 65.0, 48.0 / 65.0, 60.0 / 65.0, 1.0],
        "offline_until": [0.2, 0.4, 0.6, 0.8, 1.0],
        "version": "2.2.33",
        "patch": "4.10.3-LIVE",
        "updated": "November 12, 2026",
    })
}

fn num(expr: &str) -> f64 {
    match expr.split_once('/') {
        Some((a, b)) => a.trim().parse::<f64>().unwrap_or(0.0) / b.trim().parse::<f64>().unwrap_or(1.0),
        None => expr.trim().parse().unwrap_or(0.0),
    }
}

/// Read the timing constants out of app.js.
pub fn parse_app_js(js: &str) -> Result<Json, String> {
    let grab = |pat: &str, what: &str| -> Result<String, String> {
        Regex::new(pat).unwrap().captures(js).map(|m| m[1].to_string()).ok_or(format!("{what} not found in app.js"))
    };
    let drift: i64 =
        grab(r"CYCLE_DRIFT_MS\s*=\s*(-?\d+)", "CYCLE_DRIFT_MS")?.parse().map_err(|_| "bad CYCLE_DRIFT_MS")?;
    let on: f64 = grab(r"DESIGN_ONLINE_MIN\s*=\s*(\d+(?:\.\d+)?)", "DESIGN_ONLINE_MIN")?
        .parse()
        .map_err(|_| "bad DESIGN_ONLINE_MIN")?;
    let off: f64 = grab(r"DESIGN_OFFLINE_MIN\s*=\s*(\d+(?:\.\d+)?)", "DESIGN_OFFLINE_MIN")?
        .parse()
        .map_err(|_| "bad DESIGN_OFFLINE_MIN")?;
    let initial = grab(r#"INITIAL_OPEN_TIME\s*=\s*new Date\(\s*['"]([^'"]+)['"]"#, "INITIAL_OPEN_TIME")?;
    let version =
        Regex::new(r"@version\s+([\w.\-]+)").unwrap().captures(js).map(|m| m[1].to_string()).unwrap_or("?".into());
    if util::parse_iso(&initial).is_none() {
        return Err(format!("INITIAL_OPEN_TIME {initial} can't be read"));
    }
    if !((1.0..=1000.0).contains(&on) && (1.0..=1000.0).contains(&off) && drift.abs() < 600000) {
        return Err("implausible values in app.js".into());
    }
    let block = js.find("thresholds").map(|i| &js[i..]).unwrap_or("");
    let untils: Vec<f64> =
        Regex::new(r"until:\s*([\d.]+(?:\s*/\s*[\d.]+)?)").unwrap().captures_iter(block).map(|m| num(&m[1])).collect();
    let b = builtin();
    let (ou, fu) = if untils.len() >= 11 {
        (json!(untils[..6]), json!(untils[6..11]))
    } else {
        (b["online_until"].clone(), b["offline_until"].clone())
    };
    Ok(json!({"drift_ms": drift, "online_min": on, "offline_min": off, "initial_open": initial, "version": version,
              "online_until": ou, "offline_until": fu}))
}

/// 'Updated November 12, 2026 for Star Citizen Patch 4.10.3-LIVE ...' -> fields.
pub fn parse_page(html: &str) -> Option<(String, String)> {
    let text = Regex::new(r"<[^>]+>").unwrap().replace_all(html, " ");
    let m = Regex::new(r"Updated\s+(.+?)\s+for Star Citizen Patch\s+([\w.\-]+)").unwrap().captures(&text)?;
    Some((m[1].to_string(), m[2].to_string()))
}

#[derive(Clone, Debug)]
pub struct Calc {
    initial: f64,
    cycle: f64,
    open: f64,
    close: f64,
    on_until: Vec<f64>,
    off_until: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct HState {
    pub online: bool,
    pub remaining_s: f64,
    pub lights: Vec<&'static str>,
    pub next_change: f64,
}

fn calc_of(p: &Json) -> Option<Calc> {
    let online_ms = util::f(p, &["online_min"], 65.0) * 60000.0;
    let design = (util::f(p, &["online_min"], 65.0) + util::f(p, &["offline_min"], 120.0)) * 60000.0;
    let cycle = design + util::f(p, &["drift_ms"], 0.0);
    let open = (cycle * online_ms / design + 0.5).floor();
    let list =
        |k: &str| p[k].as_array().map(|a| a.iter().filter_map(|v| v.as_f64()).collect::<Vec<_>>()).unwrap_or_default();
    Some(Calc {
        initial: util::parse_iso(p["initial_open"].as_str()?)? * 1000.0,
        cycle,
        open,
        close: cycle - open,
        on_until: list("online_until"),
        off_until: list("offline_until"),
    })
}

pub fn state_at(c: &Calc, now: f64) -> HState {
    let now_ms = now * 1000.0;
    let t = (now_ms - c.initial).rem_euclid(c.cycle);
    let (online, remaining, frac, untils) = if t < c.open {
        (true, c.open - t, t / c.open, &c.on_until)
    } else {
        (false, c.close - (t - c.open), (t - c.open) / c.close, &c.off_until)
    };
    let i = untils.iter().position(|u| frac < *u).unwrap_or(untils.len().saturating_sub(1));
    let mut lights: Vec<&'static str> = if online {
        let g = 5usize.saturating_sub(i);
        std::iter::repeat_n("green", g).chain(std::iter::repeat_n("empty", i.min(5))).collect()
    } else {
        std::iter::repeat_n("green", i.min(5)).chain(std::iter::repeat_n("red", 5usize.saturating_sub(i))).collect()
    };
    lights.truncate(5);
    HState { online, remaining_s: remaining / 1000.0, lights, next_change: (now_ms + remaining) / 1000.0 }
}

struct Inner {
    params: Json,
    calc: Calc,
    fetched_at: Option<f64>,
    error: Option<String>,
    network: bool,
    running: bool,
}

pub struct HangarStatus {
    inner: Mutex<Inner>,
    refresh_s: f64,
    wake: (Mutex<bool>, Condvar),
    /// A stand-in for the editor's preview: (online, minutes, lights).
    pub fake: Mutex<Option<(bool, f64, Vec<&'static str>)>>,
}

impl HangarStatus {
    pub fn new(refresh_hours: f64, network: bool) -> Arc<Self> {
        let mut params = builtin();
        let mut fetched_at = None;
        if let Some(c) = util::read_json(&cache_path()) {
            if let Some(p) = c.get("params").and_then(|p| p.as_object()) {
                let mut merged = builtin();
                for (k, v) in p {
                    merged[k] = v.clone();
                }
                if calc_of(&merged).is_some() {
                    params = merged;
                    fetched_at = c.get("fetched_at").and_then(|f| f.as_f64());
                }
            }
        }
        let calc = calc_of(&params).or_else(|| calc_of(&builtin())).unwrap();
        Arc::new(HangarStatus {
            inner: Mutex::new(Inner { params, calc, fetched_at, error: None, network, running: false }),
            refresh_s: f64::max(0.25, refresh_hours) * 3600.0,
            wake: (Mutex::new(false), Condvar::new()),
            fake: Mutex::new(None),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let mut i = self.inner.lock().unwrap();
        if i.network && !i.running {
            i.running = true;
            let me = self.clone();
            std::thread::Builder::new().name("hangar".into()).spawn(move || me.run()).ok();
        }
    }

    pub fn choose(self: &Arc<Self>, network: bool) {
        let running = {
            let mut i = self.inner.lock().unwrap();
            i.network = network;
            i.running
        };
        if running {
            *self.wake.0.lock().unwrap() = true;
            self.wake.1.notify_all();
        }
        self.start();
    }

    /// For the Settings tab: which patch the timings are for, and how the last download went.
    pub fn status(&self) -> Json {
        let i = self.inner.lock().unwrap();
        json!({"patch": i.params["patch"].as_str().unwrap_or(""), "updated": i.params["updated"].as_str().unwrap_or(""),
               "checked": i.fetched_at.is_some(), "problem": i.error.is_some()})
    }

    fn run(&self) {
        loop {
            if self.inner.lock().unwrap().network {
                self.refresh();
            }
            let wait = {
                let i = self.inner.lock().unwrap();
                if i.error.is_none() {
                    self.refresh_s
                } else {
                    self.refresh_s.min(900.0)
                }
            };
            let g = self.wake.0.lock().unwrap();
            let (mut g, _) =
                self.wake.1.wait_timeout_while(g, std::time::Duration::from_secs_f64(wait), |w| !*w).unwrap();
            *g = false;
        }
    }

    pub fn refresh(&self) {
        let r = (|| -> Result<Json, String> {
            let js = String::from_utf8_lossy(&crate::net::get(APP_JS_URL, USER_AGENT, 4 << 20, 15)?).into_owned();
            let mut p = parse_app_js(&js)?;
            match crate::net::get(PAGE_URL, USER_AGENT, 4 << 20, 15).map(|b| String::from_utf8_lossy(&b).into_owned()) {
                Ok(html) => {
                    if let Some((u, pt)) = parse_page(&html) {
                        p["updated"] = json!(u);
                        p["patch"] = json!(pt);
                    }
                }
                Err(e) => log::info!("hangar page text not read: {e}"),
            }
            Ok(p)
        })();
        let mut i = self.inner.lock().unwrap();
        match r {
            Ok(mut p) => {
                for k in ["patch", "updated"] {
                    if p.get(k).is_none() {
                        p[k] = i.params.get(k).cloned().unwrap_or(json!("?"));
                    }
                }
                let changed = ["initial_open", "online_min", "offline_min", "drift_ms"]
                    .iter()
                    .any(|k| p.get(*k) != i.params.get(*k));
                if let Some(c) = calc_of(&p) {
                    i.calc = c;
                    i.params = p.clone();
                    i.fetched_at = Some(util::now());
                    i.error = None;
                    let _ = util::write_json(&cache_path(), &json!({"params": p, "fetched_at": i.fetched_at}));
                    log::info!(
                        "hangar schedule {}: app.js v{}, patch {}, first open {}",
                        if changed { "UPDATED" } else { "checked" },
                        p["version"].as_str().unwrap_or("?"),
                        p["patch"].as_str().unwrap_or("?"),
                        p["initial_open"].as_str().unwrap_or("?")
                    );
                }
            }
            Err(e) => {
                log::warn!("hangar schedule download failed, keeping the last one: {e}");
                i.error = Some(e);
            }
        }
    }

    /// (seconds it's open each time round, seconds it's closed).
    pub fn lengths(&self) -> (f64, f64) {
        let i = self.inner.lock().unwrap();
        (i.calc.open / 1000.0, i.calc.close / 1000.0)
    }

    pub fn state(&self, now: f64) -> HState {
        if let Some((online, minutes, lights)) = self.fake.lock().unwrap().clone() {
            let left = minutes * 60.0;
            return HState { online, remaining_s: left, lights, next_change: now + left };
        }
        state_at(&self.inner.lock().unwrap().calc, now)
    }
}

/// A time on this PC's clock: 9:42 PM, or 21:42.
pub fn clock(when: f64, style: &str, meridiem: bool) -> String {
    let (h, m, _) = util::local_hms(when);
    if style == "24h" {
        return format!("{h:02}:{m:02}");
    }
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if meridiem {
        format!("{h12}:{m:02} {}", if h < 12 { "AM" } else { "PM" })
    } else {
        format!("{h12}:{m:02}")
    }
}

/// When it's open, from and to: 9:42-10:47 PM, 11:42 PM-12:47 AM, or 21:42-22:47.
pub fn window(opens: f64, closes: f64, style: &str) -> String {
    let same = style != "24h" && (util::local_hms(opens).0 < 12) == (util::local_hms(closes).0 < 12);
    format!("{}-{}", clock(opens, style, !same), clock(closes, style, true))
}

pub fn closing_soon(state: &HState, minutes: f64) -> bool {
    state.online && state.remaining_s <= minutes * 60.0 && minutes > 0.0
}

/// Always HH:MM:SS.
pub fn format_countdown(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycle() {
        let c = calc_of(&builtin()).unwrap();
        let st = state_at(&c, c.initial / 1000.0 + 1.0);
        assert!(st.online);
        assert_eq!(st.lights, vec!["green"; 5]);
        let st = state_at(&c, c.initial / 1000.0 + c.open / 1000.0 + 1.0);
        assert!(!st.online);
        assert_eq!(st.lights, vec!["red"; 5]);
        assert_eq!(format_countdown(3909.4), "01:05:09");
    }
}
