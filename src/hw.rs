//! MFD hardware input: finds the MFD among game controllers and turns its reports into simple events. Button/axis
//! numbers in config.json are 1-based (as Windows shows them); events here are 0-based.
use crate::hid;
use crate::util::{self, Json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Right after a controller appears, switches that are already ON look like presses. Ignore the MFD for this long.
pub const SETTLE_S: f64 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub enum HwEvent {
    Connected,
    Disconnected,
    Button(usize, bool),
    Axis(usize, f64),
}

enum Raw {
    Attached { exact: bool, info: Mfd },
    Report(Vec<u16>, Vec<f64>),
    Detached,
}

fn want_ids(device: &Json) -> Option<(u16, u16)> {
    let p = |k: &str| {
        let v = device
            .get(k)
            .map(|v| match v {
                Json::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        u16::from_str_radix(v.trim(), 16).ok()
    };
    Some((p("vid")?, p("pid")?))
}

fn names(device: &Json) -> Vec<String> {
    device
        .get("name_contains")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_uppercase()).collect())
        .unwrap_or_default()
}

/// The MFD's controller, while it's connected.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mfd {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub buttons: usize,
    pub axes: usize,
    /// its HID path, which tells one MFD from another (and is where its button lights are sent)
    pub path: String,
}

pub const WINCTRL: u16 = 0x4098;

/// The CarrierAce MFD comes as a left, a centre and a right part: the same buttons, screen and lights, told apart only
/// by their USB product id. They're counted in this order, so with all three MFD 1 is the left one, MFD 2 the
/// centre and MFD 3 the right, which is also the order "auto" gives their screens (left to right).
pub const MFD_FAMILY: [(u16, &str); 3] = [(0xBEE1, "L"), (0xBEE0, "C"), (0xBEE2, "R")];

/// L, C or R for a CarrierAce MFD, else None.
pub fn role_of(vid: u16, pid: u16) -> Option<&'static str> {
    if vid != WINCTRL {
        return None;
    }
    MFD_FAMILY.iter().find(|(p, _)| *p == pid).map(|(_, r)| *r)
}

/// "L", "left", "C", "centre", "center", "R", "right" -> L, C or R.
pub fn parse_role(s: &str) -> Option<&'static str> {
    match s.trim().to_ascii_lowercase().as_str() {
        "l" | "left" => Some("L"),
        "c" | "centre" | "center" | "middle" => Some("C"),
        "r" | "right" => Some("R"),
        _ => None,
    }
}

/// Does this controller count as the MFD? Its USB ids are the ones in the settings, or, when those are a
/// CarrierAce MFD's, any of the three parts.
pub fn is_mfd(device: &Json, vid: u16, pid: u16) -> bool {
    match want_ids(device) {
        Some(w) if w == (vid, pid) => true,
        Some((wv, wp)) => role_of(wv, wp).is_some() && role_of(vid, pid).is_some(),
        None => false,
    }
}

/// The order MFDs are counted in: left, centre, right, then anything else, then by path.
fn mfd_order(a: &hid::Info, b: &hid::Info) -> std::cmp::Ordering {
    let rank = |c: &hid::Info| {
        MFD_FAMILY.iter().position(|(p, _)| c.vid == WINCTRL && *p == c.pid).unwrap_or(MFD_FAMILY.len())
    };
    (rank(a), a.path.to_lowercase()).cmp(&(rank(b), b.path.to_lowercase()))
}

/// Which controller a station uses when there are several MFDs: `device.path` (exact) wins, then `device.role` (L, C
/// or R), then `device.index` (0-based), then the station's own number.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pick {
    pub index: usize,
    pub path: Option<String>,
    pub role: Option<&'static str>,
}

impl Pick {
    pub fn from_cfg(device: &Json, station: usize) -> Pick {
        let index = device.get("index").and_then(|v| v.as_u64()).map(|i| i as usize).unwrap_or(station);
        let path =
            device.get("path").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let role = device.get("role").and_then(|v| v.as_str()).and_then(parse_role);
        Pick { index, path, role }
    }

    /// Choose among the controllers that are the MFD by their USB ids.
    pub fn choose<'a>(&self, exact: &[&'a hid::Info]) -> Option<&'a hid::Info> {
        if let Some(p) = &self.path {
            return exact.iter().find(|c| c.path.eq_ignore_ascii_case(p)).copied();
        }
        let mut sorted = exact.to_vec();
        sorted.sort_by(|a, b| mfd_order(a, b));
        if let Some(r) = self.role {
            return sorted.into_iter().find(|c| role_of(c.vid, c.pid) == Some(r));
        }
        sorted.get(self.index).copied()
    }

    /// Only the first MFD falls back to a controller that's merely named like one.
    pub fn may_use_names(&self) -> bool {
        self.path.is_none() && self.role.is_none() && self.index == 0
    }
}

/// Every controller that's an MFD by its USB ids, in the order `device.index` counts them.
pub fn mfd_controllers(device: &Json) -> Vec<hid::Info> {
    let mut v: Vec<hid::Info> = hid::controllers().into_iter().filter(|c| is_mfd(device, c.vid, c.pid)).collect();
    v.sort_by(mfd_order);
    v
}

pub struct InputManager {
    pub mfd: Option<Mfd>,
    /// every game controller seen, by name (for the TEST page)
    pub others: Vec<String>,
    pub device: Json,
    pub buttons_cfg: Json,
    pub axes_cfg: Json,
    rx: Option<Receiver<Raw>>,
    pub connected: bool,
    settle_until: Option<f64>,
    down: BTreeSet<u16>,
    axes: Vec<f64>,
    stop: Arc<AtomicBool>,
    pub name: Option<String>,
    /// which MFD this is, when there are several
    pub pick: Pick,
    /// the station's number, 0-based (for the log)
    pub station: usize,
}

impl InputManager {
    /// The input of MFD `station` (0-based).
    pub fn for_station(cfg: &Json, station: usize) -> Self {
        InputManager {
            pick: Pick::from_cfg(&cfg["device"], station),
            station,
            mfd: None,
            others: Vec::new(),
            device: cfg["device"].clone(),
            buttons_cfg: cfg["controls"]["buttons"].clone(),
            axes_cfg: cfg["controls"]["axes"].clone(),
            rx: None,
            connected: false,
            settle_until: None,
            down: BTreeSet::new(),
            axes: Vec::new(),
            stop: Arc::new(AtomicBool::new(false)),
            name: None,
        }
    }

    /// Settings changed: keep the mapping up to date.
    pub fn use_cfg(&mut self, cfg: &Json) {
        self.buttons_cfg = cfg["controls"]["buttons"].clone();
        self.axes_cfg = cfg["controls"]["axes"].clone();
    }

    /// Start looking for the MFD on a thread of its own.
    pub fn start(&mut self) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let device = self.device.clone();
        let stop = self.stop.clone();
        let (pick, station) = (self.pick.clone(), self.station);
        std::thread::Builder::new()
            .name(format!("hid-{}", station + 1))
            .spawn(move || watch(device, pick, station, tx, stop))
            .ok();
    }

    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Call every frame: the MFD's events since last time.
    pub fn poll(&mut self) -> Vec<HwEvent> {
        let mut out = Vec::new();
        let raws: Vec<Raw> = match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => vec![],
        };
        for raw in raws {
            match raw {
                Raw::Attached { exact, info } => {
                    self.name = Some(info.name.clone());
                    self.mfd = Some(info);
                    if self.connected && self.settle_until.is_none() {
                        out.push(HwEvent::Disconnected);
                    }
                    log::info!(
                        "  -> using it as MFD {}{}",
                        self.station + 1,
                        if exact { "" } else { " (by its name)" }
                    );
                    self.connected = true;
                    self.settle_until = Some(util::mono() + SETTLE_S);
                    self.down.clear();
                    self.axes.clear();
                }
                Raw::Report(down, axes) => {
                    let now: BTreeSet<u16> = down.into_iter().collect();
                    if self.settle_until.is_none() {
                        for b in now.difference(&self.down) {
                            let i = *b as usize - 1;
                            match self.button_action(i) {
                                None => log::info!("unmapped MFD button {} pressed", i + 1),
                                Some(a) => log::debug!("button {} down -> {a}", i + 1),
                            }
                            out.push(HwEvent::Button(i, true));
                        }
                        for b in self.down.difference(&now) {
                            out.push(HwEvent::Button(*b as usize - 1, false));
                        }
                        for (i, v) in axes.iter().enumerate() {
                            if self.axes.get(i).map(|old| (old - v).abs() > 1e-6).unwrap_or(true) {
                                // logged in steps of 5%, so a turn shows without a line per report
                                if self
                                    .axes
                                    .get(i)
                                    .map(|old| (old * 20.0).round() != (v * 20.0).round())
                                    .unwrap_or(false)
                                {
                                    log::debug!("MFD {} axis {} at {:.2}", self.station + 1, i + 1, v);
                                }
                                out.push(HwEvent::Axis(i, *v));
                            }
                        }
                    }
                    self.down = now;
                    self.axes = axes;
                }
                Raw::Detached => {
                    if self.connected {
                        log::info!("MFD {} disconnected", self.station + 1);
                        if self.settle_until.is_none() {
                            out.push(HwEvent::Disconnected);
                        }
                    }
                    self.connected = false;
                    self.mfd = None;
                    self.settle_until = None;
                    self.down.clear();
                }
            }
        }
        if let Some(t) = self.settle_until {
            if util::mono() >= t {
                self.settle_until = None;
                out.push(HwEvent::Connected);
            }
        }
        out
    }

    pub fn button_action(&self, b: usize) -> Option<String> {
        self.buttons_cfg.get((b + 1).to_string()).and_then(|v| v.as_str()).map(String::from)
    }

    /// What an axis does. With none mapped at all (config.json "controls"."axes" empty), the MFD's first axis is its
    /// BRT knob (the CarrierAce MFD has that one axis), and it sets the screen's brightness, as on the F/A-18's DDI.
    pub fn axis_mapping(&self, a: usize) -> Option<Json> {
        let none_mapped = self.axes_cfg.as_object().map(|o| o.is_empty()).unwrap_or(true);
        if none_mapped {
            return (a == 0 && self.mfd.as_ref().is_some_and(|m| m.axes > 0))
                .then(|| serde_json::json!({"action": "brightness"}));
        }
        self.axes_cfg.get((a + 1).to_string()).cloned()
    }

    /// An axis's value now, from -1 to 1.
    pub fn axis(&self, a: usize) -> f64 {
        self.axes.get(a).copied().unwrap_or(0.0)
    }

    pub fn held(&self, b: usize) -> bool {
        self.connected && self.down.contains(&((b + 1) as u16))
    }

    pub fn buttons_for(&self, action: &str) -> Vec<usize> {
        self.buttons_cfg
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(_, a)| a.as_str() == Some(action))
                    .filter_map(|(k, _)| k.parse::<usize>().ok().filter(|n| *n >= 1).map(|n| n - 1))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn action_held(&self, action: &str) -> bool {
        self.buttons_for(action).iter().any(|b| self.held(*b))
    }

    pub fn mapped_actions(&self) -> BTreeSet<String> {
        self.buttons_cfg
            .as_object()
            .map(|m| m.values().filter_map(|v| v.as_str()).map(String::from).collect())
            .unwrap_or_default()
    }

    /// Every button held right now, 0-based.
    pub fn held_buttons(&self) -> Vec<usize> {
        self.down.iter().map(|b| *b as usize - 1).collect()
    }
}

/// Look for the MFD, read it while it's there, and look again once it's gone. The MFD itself (by its USB ids) always
/// wins over a controller that's only named like one.
fn watch(device: Json, mut pick: Pick, station: usize, tx: Sender<Raw>, stop: Arc<AtomicBool>) {
    let names = if pick.may_use_names() { names(&device) } else { Vec::new() };
    let current: Arc<AtomicIsize> = Arc::new(AtomicIsize::new(0));
    let alive = Arc::new(AtomicBool::new(false));
    let mut exact_now = false;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut looked = f64::NEG_INFINITY;
    while !stop.load(Ordering::SeqCst) {
        if (!alive.load(Ordering::SeqCst) || !exact_now) && hid::worth_looking(looked) {
            looked = util::mono();
            let found = hid::controllers();
            for c in &found {
                // every station sees every controller: only the first one says so
                if seen.insert(c.path.clone()) && station == 0 {
                    log::info!("controller added: '{}' vid={:04X} pid={:04X}", c.name, c.vid, c.pid);
                }
            }
            seen.retain(|p| found.iter().any(|c| &c.path == p));
            let mfds: Vec<&hid::Info> = found.iter().filter(|c| is_mfd(&device, c.vid, c.pid)).collect();
            let exact = pick.choose(&mfds);
            // never another station's CarrierAce MFD: those are only ever chosen by their USB ids
            let named = found
                .iter()
                .filter(|c| role_of(c.vid, c.pid).is_none())
                .find(|c| names.iter().any(|n| c.name.to_uppercase().contains(n)));
            let chosen = match (exact, alive.load(Ordering::SeqCst)) {
                (Some(e), true) if !exact_now => {
                    log::info!("  -> '{}' is the MFD itself, so it's used instead", e.name);
                    hid::cancel(current.load(Ordering::SeqCst) as _);
                    while alive.load(Ordering::SeqCst) {
                        util::sleep(0.02);
                    }
                    Some((e.path.clone(), true))
                }
                (_, true) => None,
                (Some(e), false) => Some((e.path.clone(), true)),
                (None, false) => named.map(|n| (n.path.clone(), false)),
            };
            if let Some((path, exact)) = chosen {
                if let Some(reader) = hid::Reader::open(&path) {
                    let c = found.iter().find(|c| c.path == path);
                    let role = c.and_then(|c| role_of(c.vid, c.pid));
                    log::info!(
                        "MFD {} found: {} buttons, {} axes{} ({})",
                        station + 1,
                        reader.buttons,
                        reader.axes(),
                        role.map(|r| format!(", CarrierAce MFD {r}")).unwrap_or_default(),
                        path
                    );
                    // from now on this station keeps to that MFD, so unplugging another one can't move it
                    if pick.path.is_none() && pick.role.is_none() && role.is_some() {
                        pick.role = role;
                    }
                    exact_now = exact;
                    current.store(reader.handle as isize, Ordering::SeqCst);
                    alive.store(true, Ordering::SeqCst);
                    let info = Mfd {
                        name: c.map(|c| c.name.clone()).unwrap_or_default(),
                        vid: c.map(|c| c.vid).unwrap_or(0),
                        pid: c.map(|c| c.pid).unwrap_or(0),
                        buttons: reader.buttons,
                        axes: reader.axes(),
                        path: path.clone(),
                    };
                    let _ = tx.send(Raw::Attached { exact, info });
                    let (tx2, alive2) = (tx.clone(), alive.clone());
                    std::thread::Builder::new()
                        .name(format!("hid-read-{}", station + 1))
                        .spawn(move || {
                            let mut reader = reader;
                            if let Some((down, axes)) = current_state(&reader) {
                                let _ = tx2.send(Raw::Report(down, axes));
                            }
                            while let Some((down, axes)) = reader.read() {
                                if tx2.send(Raw::Report(down, axes)).is_err() {
                                    break;
                                }
                            }
                            alive2.store(false, Ordering::SeqCst);
                            let _ = tx2.send(Raw::Detached);
                        })
                        .ok();
                }
            }
        }
        util::sleep(if alive.load(Ordering::SeqCst) { 3.0 } else { 1.0 });
    }
    if alive.load(Ordering::SeqCst) {
        hid::cancel(current.load(Ordering::SeqCst) as _);
    }
}

/// The controller's state right now, so switches that are already on count as state, not presses.
fn current_state(reader: &hid::Reader) -> Option<(Vec<u16>, Vec<f64>)> {
    reader.current()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(path: &str) -> hid::Info {
        hid::Info { path: path.into(), vid: 0x4098, pid: 0xBEE0, name: "MFD".into(), usage_page: 1, usage: 4 }
    }

    #[test]
    fn each_station_gets_its_own_mfd() {
        let (a, b, c) = (
            info(r"\?\hid#vid_4098&pid_bee0#8&2"),
            info(r"\?\hid#vid_4098&pid_bee0#8&1"),
            info(r"\?\hid#vid_4098&pid_bee0#8&3"),
        );
        let all = vec![&a, &b, &c];
        let pick = |cfg: serde_json::Value, station| Pick::from_cfg(&cfg, station).choose(&all).map(|i| i.path.clone());
        // by path order, whatever order Windows lists them in
        assert_eq!(pick(json!({}), 0), Some(b.path.clone()));
        assert_eq!(pick(json!({}), 1), Some(a.path.clone()));
        assert_eq!(pick(json!({}), 2), Some(c.path.clone()));
        assert_eq!(pick(json!({}), 3), None);
        // device.index wins over the station's number, device.path over both
        assert_eq!(pick(json!({"index": 2}), 0), Some(c.path.clone()));
        assert_eq!(pick(json!({"index": 2, "path": a.path.to_uppercase()}), 0), Some(a.path.clone()));
        assert_eq!(pick(json!({"path": "nope"}), 0), None);
        assert_eq!(pick(json!({"path": "  "}), 1), Some(a.path.clone()));
    }

    #[test]
    fn only_the_first_mfd_goes_by_name() {
        assert!(Pick::from_cfg(&json!({}), 0).may_use_names());
        assert!(!Pick::from_cfg(&json!({}), 1).may_use_names());
        assert!(!Pick::from_cfg(&json!({"path": "x"}), 0).may_use_names());
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;
    use serde_json::json;

    fn info(pid: u16, path: &str) -> hid::Info {
        hid::Info { path: path.into(), vid: WINCTRL, pid, name: "MFD".into(), usage_page: 1, usage: 4 }
    }

    #[test]
    fn left_centre_right() {
        let device = json!({"vid": "4098", "pid": "BEE0"});
        assert!(
            is_mfd(&device, WINCTRL, 0xBEE1) && is_mfd(&device, WINCTRL, 0xBEE2) && is_mfd(&device, WINCTRL, 0xBEE0)
        );
        assert!(!is_mfd(&device, WINCTRL, 0xBE62) && !is_mfd(&device, 0x1234, 0xBEE1));
        // another device in the settings only ever matches itself
        assert!(!is_mfd(&json!({"vid": "1234", "pid": "0001"}), WINCTRL, 0xBEE1));
        let (r, c, l) = (info(0xBEE2, "a"), info(0xBEE0, "b"), info(0xBEE1, "c"));
        let all = vec![&r, &c, &l];
        let pick = |cfg: serde_json::Value, station| Pick::from_cfg(&cfg, station).choose(&all).map(|i| i.pid);
        assert_eq!(pick(json!({}), 0), Some(0xBEE1));
        assert_eq!(pick(json!({}), 1), Some(0xBEE0));
        assert_eq!(pick(json!({}), 2), Some(0xBEE2));
        assert_eq!(pick(json!({"role": "right"}), 0), Some(0xBEE2));
        assert_eq!(pick(json!({"role": "C"}), 2), Some(0xBEE0));
        // a role that isn't plugged in waits instead of taking another MFD
        let only_c = vec![&c];
        assert_eq!(Pick::from_cfg(&json!({"role": "L"}), 0).choose(&only_c).map(|i| i.pid), None);
        assert!(!Pick::from_cfg(&json!({"role": "L"}), 0).may_use_names());
    }
}
