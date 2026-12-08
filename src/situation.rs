//! What you're doing in the game, from its telemetry: on foot, or seated in which ship and which kind of seat, and
//! whether that ship's power is on. The effects and the panels that change by themselves both follow this.
//! See the Python original's docstring for the situation keys (foot, seat, seat:ROLE, ship:NAMES[:ROLE]).
use crate::telemetry::ShipData;

pub const SETTLE_S: f64 = 0.35;
pub const SIT_SETTLE_S: f64 = 0.15;
pub const ROLES: [&str; 2] = ["PILOT", "GUNNER"];
pub const MAX_SHIP_NAME: usize = 30;
pub const MAX_SHIPS_IN_RULE: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub where_: &'static str,
    pub ship: Option<String>,
    pub role: Option<String>,
    pub alias: Option<String>,
}

/// What the game says right now, or None if it isn't saying.
pub fn read(tel: &ShipData) -> Option<Now> {
    if !tel.live {
        return None;
    }
    let loco = tel.locomotion.as_deref()?;
    let role = tel.crew_role.clone().filter(|r| ROLES.contains(&r.as_str()) || r == "CREW");
    if loco == "SEATED" && tel.ship.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
        return Some(Now { where_: "seat", ship: tel.ship.clone(), role, alias: tel.ship_alias.clone() });
    }
    if loco == "ON_FOOT" || loco == "EVA" {
        return Some(Now { where_: "foot", ship: None, role: None, alias: None });
    }
    Some(Now { where_: "other", ship: None, role: None, alias: None })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Sit(Option<String>, Option<String>),
    Stand(Option<String>),
    Power(bool, Option<String>),
}

#[derive(Default)]
pub struct Situation {
    pub now: Option<Now>,
    seen: Option<Now>,
    since: f64,
    power: Option<bool>,
    seat: (Option<String>, Option<String>, f64),
}

impl Situation {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget what the game said: the next thing it says isn't a change.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Follow the game. Returns what changed.
    pub fn update(&mut self, tel: &ShipData, t: f64) -> Vec<Change> {
        let mut seen = read(tel);
        if let Some(s) = seen.as_mut() {
            if s.where_ == "seat" {
                let (ship, role, when) = self.seat.clone();
                if s.role.is_some() {
                    self.seat = (s.ship.clone(), s.role.clone(), t);
                } else if ship == s.ship && t - when < SETTLE_S {
                    s.role = role;
                }
            }
        }
        if seen != self.seen {
            self.seen = seen.clone();
            self.since = t;
        }
        let mut changes = Vec::new();
        let Some(seen) = seen else {
            self.now = None;
            self.power = None;
            return changes;
        };
        let sitting = seen.where_ == "seat"
            && seen.role.is_some()
            && self.now.as_ref().map(|n| n.where_ != "seat").unwrap_or(false);
        if Some(&seen) != self.now.as_ref() && t - self.since >= if sitting { SIT_SETTLE_S } else { SETTLE_S } {
            let was = self.now.replace(seen.clone());
            if let Some(was) = &was {
                if seen.where_ == "seat" && (was.where_ != "seat" || was.ship != seen.ship) {
                    changes.push(Change::Sit(seen.ship.clone(), seen.role.clone()));
                } else if was.where_ == "seat" && seen.where_ != "seat" {
                    changes.push(Change::Stand(was.ship.clone()));
                }
            }
            if was.as_ref().map(|w| w.ship != seen.ship).unwrap_or(true) {
                self.power = None;
            }
        }
        if let Some(now) = &self.now {
            if now.where_ == "seat" && &seen == now {
                let power = tel.power.get("PWR").copied();
                if let (Some(p), Some(old)) = (power, self.power) {
                    if p != old {
                        changes.push(Change::Power(p, now.ship.clone()));
                    }
                }
                if power.is_some() {
                    self.power = power;
                }
            }
        }
        changes
    }
}

/// For the log: "on foot", or "in ARGO MOLE (gunner seat)".
pub fn describe(now: &Now) -> String {
    if now.where_ == "foot" {
        return "on foot".into();
    }
    let mut s = format!("in {}", now.ship.as_deref().unwrap_or(""));
    if let Some(r) = &now.role {
        s += &format!(" ({} seat)", r.to_lowercase());
    }
    s
}

fn ship_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_uppercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || " .'-".contains(c))
}

/// A ship's name as a rule has it (capitals, single spaces), or None if it can't be one.
pub fn ship_name(name: &str) -> Option<String> {
    let n = name.to_uppercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let len = n.chars().count();
    if len > 0 && len <= MAX_SHIP_NAME && ship_name_ok(&n) {
        Some(n)
    } else {
        None
    }
}

/// A situation key as it's kept, or None if it isn't one.
pub fn clean_key(key: &str) -> Option<String> {
    let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
    if key == "foot" {
        return Some(key.into());
    }
    if kind == "seat" {
        if key == "seat" {
            return Some("seat".into());
        }
        let r = rest.to_uppercase();
        return if ROLES.contains(&r.as_str()) { Some(format!("seat:{r}")) } else { None };
    }
    if kind != "ship" {
        return None;
    }
    let (names, role) = rest.split_once(':').unwrap_or((rest, ""));
    let names = ship_names(names)?;
    let role = role.to_uppercase();
    if !role.is_empty() && !ROLES.contains(&role.as_str()) {
        return None;
    }
    Some(format!("ship:{}{}", names.join(", "), if role.is_empty() { String::new() } else { format!(":{role}") }))
}

/// The ships a rule is for: names or parts of names, with commas between. None if it can't be one.
pub fn ship_names(text: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = text.split(',').collect();
    let mut names: Vec<String> = Vec::new();
    for p in &parts {
        if let Some(n) = ship_name(p) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    let ok = !names.is_empty()
        && names.len() <= MAX_SHIPS_IN_RULE
        && parts.iter().all(|p| ship_name(p).is_some() || p.trim().is_empty());
    if ok {
        Some(names)
    } else {
        None
    }
}

/// Does a rule's ship fit this ship? Each word of one of its names must start one of the ship's words.
pub fn ship_matches(names: &str, ship: Option<&str>) -> bool {
    let Some(ship) = ship.filter(|s| !s.is_empty()) else { return false };
    let up = ship.to_uppercase();
    let words: Vec<&str> = up.split_whitespace().collect();
    names.split(", ").any(|name| name.split_whitespace().all(|part| words.iter().any(|w| w.starts_with(part))))
}

/// How well a situation key fits what you're doing: None if it doesn't, otherwise higher for a more particular one.
pub fn fits(key: &str, now: &Now) -> Option<u8> {
    let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
    if kind == "foot" {
        return if now.where_ == "foot" { Some(0) } else { None };
    }
    if now.where_ != "seat" {
        return None;
    }
    if kind == "seat" {
        return if rest.is_empty() {
            Some(0)
        } else if now.role.as_deref() == Some(rest) {
            Some(1)
        } else {
            None
        };
    }
    let (names, role) = rest.split_once(':').unwrap_or((rest, ""));
    if !ship_matches(names, now.ship.as_deref()) && !ship_matches(names, now.alias.as_deref()) {
        return None;
    }
    if role.is_empty() {
        Some(2)
    } else if now.role.as_deref() == Some(role) {
        Some(3)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys() {
        assert_eq!(clean_key("ship:mole, prosp:gunner").as_deref(), Some("ship:MOLE, PROSP:GUNNER"));
        assert_eq!(clean_key("seat:pilot").as_deref(), Some("seat:PILOT"));
        assert_eq!(clean_key("seat:crew"), None);
        assert!(ship_matches("PROSP", Some("MISC PROSPECTOR")));
        assert!(!ship_matches("MOLEX", Some("ARGO MOLE")));
    }
}
