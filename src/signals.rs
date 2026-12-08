//! Signals: the game's data as named values, the one thing bindings read. A source publishes them (Star Citizen's is
//! here; a generic JSON one comes later), and nothing downstream knows which game they came from. A value the game
//! doesn't give right now is missing, not zero: telemetry's are all missing while it isn't live.
use crate::core::Core;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Text(String),
}

impl Value {
    /// As a window shows it: whole numbers without a decimal point, others with up to three decimals.
    pub fn text(&self) -> String {
        match self {
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{n:.0}"),
            Value::Num(n) => {
                let s = format!("{n:.3}");
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
            Value::Bool(true) => "ON".into(),
            Value::Bool(false) => "OFF".into(),
            Value::Text(s) => s.clone(),
        }
    }

    /// On or off: a number is on unless it's 0, a text unless it's empty.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Num(n) => *n != 0.0,
            Value::Bool(b) => *b,
            Value::Text(s) => !s.is_empty(),
        }
    }

    pub fn json(&self) -> serde_json::Value {
        match self {
            Value::Num(n) => serde_json::json!(n),
            Value::Bool(b) => serde_json::json!(b),
            Value::Text(s) => serde_json::json!(s),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Signals(BTreeMap<String, Value>);

impl Signals {
    pub fn set(&mut self, name: &str, v: Option<Value>) {
        match v {
            Some(v) => {
                self.0.insert(name.to_string(), v);
            }
            None => {
                self.0.remove(name);
            }
        }
    }

    pub fn num(&mut self, name: &str, v: Option<f64>) {
        self.set(name, v.filter(|x| x.is_finite()).map(Value::Num));
    }

    pub fn flag(&mut self, name: &str, v: Option<bool>) {
        self.set(name, v.map(Value::Bool));
    }

    pub fn text(&mut self, name: &str, v: Option<&str>) {
        self.set(name, v.map(|s| Value::Text(s.to_string())));
    }

    /// By its name; a name typed in another case still finds it.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name).or_else(|| self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0.iter()
    }
}

/// Star Citizen's signals, as the pack `assets/games/star-citizen.json` lists them.
pub fn star_citizen(c: &Core, game_in_front: bool) -> Signals {
    let t = c.tel();
    let mut s = Signals::default();
    s.flag("game.running", c.power.game);
    s.flag("game.front", Some(game_in_front));
    s.flag("game.live", Some(t.live));
    let (h, m, _) = crate::util::local_hms(crate::util::now());
    s.text("time.local", Some(&format!("{h:02}:{m:02}")));
    s.text("time.hhmm", Some(&format!("{h:02}{m:02}")));
    s.num("time.hours", Some(h as f64));
    s.num("time.minutes", Some(m as f64));
    s.num("app.mfd_page", crate::core::PageId::ALL.iter().position(|p| *p == c.page).map(|i| i as f64 + 1.0));
    s.num("app.mfds", Some(c.stations as f64));
    if !t.live {
        return s;
    }
    s.text("ship.name", t.ship_alias.as_deref().or(t.ship.as_deref()));
    s.num("ship.speed", t.speed);
    s.num("ship.altitude", t.altitude);
    s.num("ship.radar_alt", t.radar_alt);
    s.num("ship.vsi", t.vsi);
    s.num("ship.heading", t.heading.map(|h| h.rem_euclid(360.0)));
    s.num("ship.g", t.g.map(|g| g.0));
    s.flag("ship.boost", t.boost.map(|b| b.0));
    s.num("ship.hydrogen", t.h2.map(|f| f * 100.0));
    s.num("ship.quantum_fuel", t.qt.map(|f| f * 100.0));
    s.text("ship.gear", t.gear.as_deref());
    s.text("ship.vtol", t.vtol.as_deref());
    s.flag("ship.landed", t.landed);
    s.flag("ship.lights", t.lights);
    s.flag("ship.light_amp", t.light_amp);
    s.flag("ship.doors_open", t.doors_open);
    s.flag("ship.doors_locked", t.doors_locked);
    s.flag("ship.staggered", t.staggered_fire);
    s.text("weapons.preset", t.weapon_preset.as_deref());
    if !t.weapons.is_empty() {
        s.num("weapons.count", Some(t.weapons.len() as f64));
        s.num("weapons.powered", Some(t.weapons.iter().filter(|w| w.powered).count() as f64));
        s.num("weapons.ready", Some(t.weapons.iter().filter(|w| w.ready).count() as f64));
    }
    s.flag("weapons.gimbals_locked", t.gimbals_locked);
    s.num("cm.decoys", t.decoys.map(f64::from));
    s.num("cm.noise", t.noise.map(f64::from));
    s.flag("ship.quantum", Some(t.quantum));
    for (k, on) in &t.power {
        s.flag(&format!("power.{k}"), Some(*on));
    }
    for (k, on) in &t.ifcs {
        s.flag(&format!("ifcs.{k}"), Some(*on));
    }
    let label = |key: &str| {
        crate::telemetry::ANNUN
            .iter()
            .find(|a| a.0 == key)
            .map(|a| a.1.to_string())
            .unwrap_or_else(|| key.to_uppercase())
    };
    for (k, v) in &t.annun {
        s.text(&format!("caution.{}", label(k)), Some(v));
    }
    s.num("cautions", Some(t.annun.values().filter(|v| v.starts_with("MINOR")).count() as f64));
    s.num("warnings", Some(t.annun.values().filter(|v| v.starts_with("MAJOR")).count() as f64));
    s.flag("nav.waypoint_set", Some(t.wp_name.is_some()));
    s.text("nav.waypoint", t.wp_name.as_deref());
    s.num("nav.range", t.wp_range);
    s.num("nav.bearing", t.wp_bearing);
    s.num(
        "nav.time_to_go",
        match (t.wp_range, t.speed) {
            (Some(r), Some(v)) if v > 1.0 => Some((r * 1000.0 / v).floor()),
            _ => None,
        },
    );
    s.num("health", t.health);
    s.num("oxygen", t.oxygen);
    s.flag("on_foot", t.on_foot);
    s.num("ext_temp", t.ext_temp);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_show_as_a_window_would() {
        assert_eq!(Value::Num(212.0).text(), "212");
        assert_eq!(Value::Num(-3.0).text(), "-3");
        assert_eq!(Value::Num(1.25).text(), "1.25");
        assert_eq!(Value::Num(1.0 / 3.0).text(), "0.333");
        assert_eq!(Value::Num(2.5000001).text(), "2.5");
        assert_eq!(Value::Bool(true).text(), "ON");
        assert_eq!(Value::Text("GEAR".into()).text(), "GEAR");
        assert!(!Value::Num(0.0).truthy() && Value::Num(0.1).truthy());
        assert!(!Value::Text(String::new()).truthy() && Value::Text("x".into()).truthy());
    }

    #[test]
    fn a_missing_value_is_left_out_and_names_ignore_case() {
        let mut s = Signals::default();
        s.num("ship.speed", Some(10.0));
        s.num("ship.altitude", Some(f64::NAN));
        s.flag("power.SHLD", Some(true));
        assert_eq!(s.get("ship.speed"), Some(&Value::Num(10.0)));
        assert_eq!(s.get("ship.altitude"), None, "not a number counts as missing");
        assert_eq!(s.get("power.shld"), Some(&Value::Bool(true)));
        s.num("ship.speed", None);
        assert_eq!(s.get("ship.speed"), None, "a value that went missing is gone");
    }
}
