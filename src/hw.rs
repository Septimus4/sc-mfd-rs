//! MFD hardware input: finds the MFD among game controllers and turns its reports into simple events. Button/axis
//! numbers in config.json are 1-based (as Windows shows them); events here are 0-based.
use crate::config::Model;
use crate::hid;
use crate::util::{self, Json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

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
    /// its knob for the screen's brightness, if that's an axis (0-based)
    pub knob: Option<usize>,
}

impl Mfd {
    pub fn model(&self) -> Option<Model> {
        model_of(self.vid, self.pid)
    }
}

pub const WINCTRL: u16 = 0x4098;
pub const MOZA: u16 = 0x346E;
/// The FMP18's displays. The left and right one are the same to Windows. Its front panel (0x1300) has no screen.
pub const DDI: u16 = 0x1301;
pub const AMPCD: u16 = 0x1302;
/// the HID usage of the AMPCD's OFF / BRT knob (Rx)
const RX: u16 = 0x33;

/// The CarrierAce MFD comes as a left, a centre and a right part: the same buttons, screen and lights, told apart only
/// by their USB product id. They're counted in this order, so with all three MFD 1 is the left one, MFD 2 the
/// centre and MFD 3 the right, which is also the order "auto" gives their screens (left to right).
pub const MFD_FAMILY: [(u16, &str); 3] = [(0xBEE1, "L"), (0xBEE0, "C"), (0xBEE2, "R")];

/// Which of the MFDs this app knows this is, or None.
pub fn model_of(vid: u16, pid: u16) -> Option<Model> {
    match (vid, pid) {
        (MOZA, DDI) => Some(Model::Ddi),
        (MOZA, AMPCD) => Some(Model::Ampcd),
        _ => role_of(vid, pid).map(|_| Model::CarrierAce),
    }
}

const MAKES: [(u16, &str); 2] = [(WINCTRL, "WINCTRL"), (MOZA, "MOZA")];

/// `device.make`, for a role that MFDs of two makes have.
pub fn parse_make(s: &str) -> Option<u16> {
    MAKES.iter().find(|(_, name)| name.eq_ignore_ascii_case(s.trim())).map(|(vid, _)| *vid)
}

pub fn make_name(vid: u16) -> &'static str {
    MAKES.iter().find(|(v, _)| *v == vid).map_or("", |(_, name)| name)
}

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

/// Does this controller count as the MFD? Its USB ids are the ones in the settings, or, when those are a known MFD's
/// (as they are unless you've changed them), any known MFD's.
pub fn is_mfd(device: &Json, vid: u16, pid: u16) -> bool {
    match want_ids(device) {
        Some(w) if w == (vid, pid) => true,
        Some((wv, wp)) => model_of(wv, wp).is_some() && model_of(vid, pid).is_some(),
        None => false,
    }
}

/// The MFDs in the order they're counted in, each with its role: left, centre, right, then anything else, by path.
/// A FMP18's left and right displays can't be told apart, so `sides` says which path is which (see new_sides). One
/// that's on its own, with neither of those there, is taken for the left one.
pub fn in_order<'a>(found: &[&'a hid::Info], sides: Option<&Sides>) -> Vec<Placed<'a>> {
    let mut v = found.to_vec();
    v.sort_by_key(|c| c.path.to_lowercase());
    let sides = new_sides(&v, sides).filter(|s| v.iter().any(|c| s.contains(&c.path.to_lowercase())));
    let mut alone = Some("L");
    let mut centre = Some("C");
    let mut out: Vec<_> = v
        .into_iter()
        .map(|c| {
            let role = match model_of(c.vid, c.pid) {
                Some(Model::Ddi) => match &sides {
                    Some(s) => s.iter().position(|p| *p == c.path.to_lowercase()).map(|i| ["L", "R"][i]),
                    None => alone.take(),
                },
                Some(Model::Ampcd) => centre.take(),
                _ => role_of(c.vid, c.pid),
            };
            (c, role)
        })
        .collect();
    out.sort_by_key(|(c, role)| {
        let place = MFD_FAMILY.iter().position(|(_, r)| Some(*r) == *role).unwrap_or(MFD_FAMILY.len());
        (role.is_none(), c.vid != WINCTRL, place)
    });
    out
}

/// An MFD, and its role if it has one.
pub type Placed<'a> = (&'a hid::Info, Option<&'static str>);
/// The paths (in small letters) of a FMP18's left and right display.
pub type Sides = [String; 2];

/// Which display is the left one and which the right: the first and second by path, once both have been there at the
/// same time. After that each stays what it is, whichever is unplugged, and one that's moved to another USB port takes
/// the place of the one that's missing.
fn new_sides(found: &[&hid::Info], known: Option<&Sides>) -> Option<Sides> {
    let mut here: Vec<String> =
        found.iter().filter(|c| model_of(c.vid, c.pid) == Some(Model::Ddi)).map(|c| c.path.to_lowercase()).collect();
    here.sort();
    let both = |v: &[String]| v.get(..2).map(|p| [p[0].clone(), p[1].clone()]);
    let Some(known) = known else { return both(&here) };
    let mut new = here.iter().filter(|p| !known.contains(p));
    let mut sides = known.clone();
    match [here.contains(&known[0]), here.contains(&known[1])] {
        [false, false] => return both(&here).or(Some(sides)),
        [false, true] => new.next().map(|p| sides[0] = p.clone()),
        [true, false] => new.next().map(|p| sides[1] = p.clone()),
        [true, true] => None,
    };
    Some(sides)
}

/// What the MFDs' watchers share, so that no two of them use the same one.
struct Pairing {
    sides: Option<Sides>,
    /// the path (in small letters) of the one each station uses
    used: BTreeMap<usize, String>,
}

static PAIRING: Mutex<Pairing> = Mutex::new(Pairing { sides: None, used: BTreeMap::new() });

impl Pairing {
    /// This station's MFD among those plugged in. No other station gets it from now on.
    fn give<'a>(&mut self, station: usize, pick: &Pick, mfds: &[&'a hid::Info]) -> Option<Placed<'a>> {
        self.sides = new_sides(mfds, self.sides.as_ref());
        let taken: Vec<&String> = self.used.iter().filter(|(s, _)| **s != station).map(|(_, p)| p).collect();
        let got = pick.choose(mfds, self.sides.as_ref(), &taken);
        match got {
            Some((c, _)) => drop(self.used.insert(station, c.path.to_lowercase())),
            // one it may still be reading stays its own while it's there
            None => self.used.retain(|s, p| *s != station || mfds.iter().any(|c| c.path.to_lowercase() == *p)),
        }
        got
    }

    /// Is it known whether this display is the left or the right one?
    fn sure(&self, path: &str) -> bool {
        self.sides.as_ref().is_some_and(|s| s.contains(&path.to_lowercase()))
    }
}

/// Roles for the MFDs that have none yet: those plugged in first, then the ones that aren't. `present` is what's
/// plugged in (make, role), `taken` the roles already given. The make is named only where two makes have that role.
pub fn free_roles(
    present: &[(u16, &'static str)],
    taken: &[(Option<u16>, &'static str)],
) -> Vec<(Option<u16>, &'static str)> {
    let mut left: Vec<(u16, &'static str)> = Vec::new();
    for p in present {
        if !left.contains(p) {
            left.push(*p);
        }
    }
    let shared: Vec<&str> =
        left.iter().filter(|(v, r)| left.iter().any(|(v2, r2)| r == r2 && v != v2)).map(|(_, r)| *r).collect();
    for (make, role) in taken {
        if let Some(i) = left.iter().position(|(v, r)| r == role && make.is_none_or(|m| m == *v)) {
            left.remove(i);
        }
    }
    let away = MFD_FAMILY.iter().map(|(_, r)| *r);
    let away = away.filter(|r| !present.iter().any(|p| p.1 == *r) && !taken.iter().any(|t| t.1 == *r));
    left.iter().map(|(v, r)| (shared.contains(r).then_some(*v), *r)).chain(away.map(|r| (None, r))).collect()
}

/// Which controller a station uses when there are several MFDs: `device.path` (exact) wins, then `device.role` (L, C
/// or R), then `device.index` (0-based), then the station's own number.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pick {
    pub index: usize,
    pub path: Option<String>,
    pub role: Option<&'static str>,
    /// only this make's MFD has the role
    pub make: Option<u16>,
}

impl Pick {
    pub fn from_cfg(device: &Json, station: usize) -> Pick {
        let index = device.get("index").and_then(|v| v.as_u64()).map(|i| i as usize).unwrap_or(station);
        let path =
            device.get("path").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let role = device.get("role").and_then(|v| v.as_str()).and_then(parse_role);
        let make = device.get("make").and_then(|v| v.as_str()).and_then(parse_make);
        Pick { index, path, role, make }
    }

    /// Choose among the controllers that are the MFD by their USB ids.
    pub fn choose<'a>(&self, exact: &[&'a hid::Info], sides: Option<&Sides>, taken: &[&String]) -> Option<Placed<'a>> {
        if let Some(p) = &self.path {
            return exact.iter().find(|c| c.path.eq_ignore_ascii_case(p)).map(|c| (*c, None));
        }
        let free = |c: &hid::Info| !taken.iter().any(|p| **p == c.path.to_lowercase());
        let mut sorted = in_order(exact, sides).into_iter();
        match self.role {
            Some(r) => {
                sorted.find(|(c, role)| *role == Some(r) && self.make.is_none_or(|make| make == c.vid) && free(c))
            }
            None => sorted.nth(self.index).filter(|(c, _)| free(c)),
        }
    }

    /// Only the first MFD falls back to a controller that's merely named like one.
    pub fn may_use_names(&self) -> bool {
        self.path.is_none() && self.role.is_none() && self.index == 0
    }
}

/// Every controller that's an MFD by its USB ids, in the order `device.index` counts them, with its role.
pub fn mfd_controllers(device: &Json) -> Vec<(hid::Info, Option<&'static str>)> {
    let found: Vec<hid::Info> = hid::controllers().into_iter().filter(|c| is_mfd(device, c.vid, c.pid)).collect();
    let order: Vec<(String, Option<&'static str>)> =
        in_order(&found.iter().collect::<Vec<_>>(), None).into_iter().map(|(c, r)| (c.path.clone(), r)).collect();
    let mut found = found;
    order
        .into_iter()
        .filter_map(|(path, r)| {
            let at = found.iter().position(|c| c.path == path)?;
            Some((found.swap_remove(at), r))
        })
        .collect()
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

    /// What an axis does. With none mapped at all (config.json "controls"."axes" empty), the MFD's BRT knob (Mfd::knob)
    /// sets the screen's brightness, as on the F/A-18's DDI.
    pub fn axis_mapping(&self, a: usize) -> Option<Json> {
        let none_mapped = self.axes_cfg.as_object().map(|o| o.is_empty()).unwrap_or(true);
        if none_mapped {
            return (self.mfd.as_ref().is_some_and(|m| m.knob == Some(a)))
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

    /// These buttons (1-based) are down.
    #[cfg(test)]
    pub fn hold_for_test(&mut self, down: &[u16]) {
        self.connected = true;
        self.down = down.iter().copied().collect();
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
    let mut alone: Option<String> = None;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut looked = f64::NEG_INFINITY;
    while !stop.load(Ordering::SeqCst) {
        // a display that came alone may turn out to be the other one, once both are there
        let unsure = alone.as_ref().is_some_and(|p| !PAIRING.lock().unwrap().sure(p));
        if (!alive.load(Ordering::SeqCst) || !exact_now || unsure) && hid::worth_looking(looked) {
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
            let got = PAIRING.lock().unwrap().give(station, &pick, &mfds);
            let exact = got.map(|(c, _)| c);
            // never another station's MFD: the known ones are only ever chosen by their USB ids
            let named = found
                .iter()
                .filter(|c| model_of(c.vid, c.pid).is_none())
                .find(|c| names.iter().any(|n| c.name.to_uppercase().contains(n)));
            let chosen = match (exact, alive.load(Ordering::SeqCst)) {
                (Some(e), true) if !exact_now || alone.as_ref().is_some_and(|p| *p != e.path) => {
                    if exact_now {
                        log::info!(
                            "  -> both of the FMP18's DDIs are here now, and MFD {}'s is the other",
                            station + 1
                        );
                    } else {
                        log::info!("  -> '{}' is the MFD itself, so it's used instead", e.name);
                    }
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
                    let model = c.and_then(|c| model_of(c.vid, c.pid));
                    log::info!(
                        "MFD {} found: {} buttons, {} axes{} ({})",
                        station + 1,
                        reader.buttons,
                        reader.axes(),
                        match (model, role) {
                            (Some(Model::Ddi), _) => ", MOZA DDI".into(),
                            (Some(Model::Ampcd), _) => ", MOZA AMPCD".into(),
                            (_, Some(r)) => format!(", CarrierAce MFD {r}"),
                            _ => String::new(),
                        },
                        path
                    );
                    // from now on this station keeps to that MFD, so unplugging another one can't move it
                    alone = None;
                    if exact && pick.path.is_none() && model.is_some() {
                        let place = got.and_then(|(_, r)| r);
                        pick.make = c.map(|c| c.vid);
                        pick.role = pick.role.or(place);
                        if pick.role.is_none() {
                            pick.path = Some(path.clone()); // a third DDI has no place of its own
                        } else if model == Some(Model::Ddi) {
                            alone = Some(path.clone());
                        }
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
                        // a DDI has no such axis (its BRT knob clicks); one that reads zero must not turn its screen off
                        knob: match model {
                            Some(Model::Ddi) => None,
                            Some(Model::Ampcd) => reader.axis_of(RX),
                            _ => (reader.axes() > 0).then_some(0),
                        },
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
    fn the_fmp18s_displays_are_left_centre_and_right() {
        let of = |path: &str, pid| hid::Info { vid: MOZA, pid, ..info(path) };
        let (right, centre, left) = (of("3", DDI), of("2", AMPCD), of("1", DDI));
        let all = vec![&right, &centre, &left];
        let roles: Vec<_> = in_order(&all, None).into_iter().map(|(c, r)| (c.path.as_str(), r)).collect();
        assert_eq!(roles, [("1", Some("L")), ("2", Some("C")), ("3", Some("R"))]);
        let pick = |cfg: serde_json::Value| Pick::from_cfg(&cfg, 0).choose(&all, None, &[]).map(|i| i.0.path.clone());
        assert_eq!(pick(json!({"role": "R"})), Some("3".into()));
        assert_eq!(pick(json!({"index": 1})), Some("2".into()));
        // the usual settings, which name a CarrierAce MFD, find them too, but not the front panel
        let device = json!({"vid": "4098", "pid": "BEE0"});
        assert!(is_mfd(&device, MOZA, DDI) && is_mfd(&device, MOZA, AMPCD) && !is_mfd(&device, MOZA, 0x1300));
        // CarrierAce MFDs are counted first
        let ours = info("9");
        let first = in_order(&[&left, &ours], None)[0].0.path.clone();
        assert_eq!(first, "9");
    }

    /// Which displays three MFDs (L, C, R) get, when these are plugged in one after the other.
    #[test]
    fn no_two_mfds_get_the_same_display() {
        let of = |path: &str, pid| hid::Info { vid: MOZA, pid, ..info(path) };
        let (one, two, three, five) = (of("1", DDI), of("2", AMPCD), of("3", DDI), of("5", DDI));
        let role = |r: &str| Pick::from_cfg(&json!({ "role": r }), 0);
        let (l, c, r) = (role("L"), role("C"), role("R"));
        let mut p = Pairing { sides: None, used: BTreeMap::new() };
        let path = |got: Option<Placed>| got.map(|(c, _)| c.path.clone());
        // the right one is there first, alone: it's taken for the left one, until that one comes
        assert_eq!(path(p.give(0, &l, &[&three])), Some("3".into()));
        assert_eq!(path(p.give(2, &r, &[&three])), None);
        assert!(!p.sure("3"));
        let all = [&three, &two, &one];
        assert_eq!(path(p.give(2, &r, &all)), None, "MFD 1 still has it");
        assert_eq!(path(p.give(0, &l, &all)), Some("1".into()));
        assert_eq!(path(p.give(2, &r, &all)), Some("3".into()));
        assert_eq!(path(p.give(1, &c, &all)), Some("2".into()));
        assert!(p.sure("1") && p.sure("3"));
        // with the left one unplugged, the right one stays the right one
        assert_eq!(path(p.give(0, &l, &[&three, &two])), None);
        assert_eq!(path(p.give(2, &r, &[&three, &two])), Some("3".into()));
        // it comes back on another USB port
        assert_eq!(path(p.give(0, &l, &[&three, &two, &five])), Some("5".into()));
        assert_eq!(path(p.give(2, &r, &[&three, &two, &five])), Some("3".into()));
        assert!(p.sure("5") && !p.sure("1"));
        // and the centre one too
        let moved = of("9", AMPCD);
        assert_eq!(path(p.give(1, &c, &[&three, &moved, &five])), Some("9".into()));
        // one that's chosen by its place in the list doesn't take another's either
        let by_index = Pick::from_cfg(&json!({ "index": 0 }), 3);
        assert_eq!(path(p.give(3, &by_index, &[&three, &moved, &five])), None);
    }

    #[test]
    fn mfds_of_two_makes_each_get_their_own() {
        let of = |path: &str, pid| hid::Info { vid: MOZA, pid, ..info(path) };
        let (ours, left, centre, right) = (info("9"), of("1", DDI), of("2", AMPCD), of("3", DDI));
        let all = [&ours, &left, &centre, &right];
        let present: Vec<_> = in_order(&all, None).into_iter().map(|(c, r)| (c.vid, r.unwrap())).collect();
        let roles = free_roles(&present, &[]);
        assert_eq!(roles, [(Some(WINCTRL), "C"), (None, "L"), (Some(MOZA), "C"), (None, "R")]);
        let mut p = Pairing { sides: None, used: BTreeMap::new() };
        let mut got = Vec::new();
        for (n, (make, role)) in roles.iter().enumerate() {
            let cfg = json!({ "role": role, "make": make.map(make_name) });
            got.push(p.give(n, &Pick::from_cfg(&cfg, n), &all).unwrap().0.path.clone());
        }
        assert_eq!(got, ["9", "1", "2", "3"]);
        // an MFD that already has a role keeps it, and one make's MFDs are given out as before
        assert_eq!(free_roles(&present, &[(None, "C")]), [(None, "L"), (Some(MOZA), "C"), (None, "R")]);
        assert_eq!(free_roles(&[(WINCTRL, "C")], &[]), [(None, "C"), (None, "L"), (None, "R")]);
        assert_eq!(free_roles(&[(WINCTRL, "L"), (WINCTRL, "R")], &[(None, "R")]), [(None, "L"), (None, "C")]);
    }

    #[test]
    fn each_station_gets_its_own_mfd() {
        let (a, b, c) = (
            info(r"\?\hid#vid_4098&pid_bee0#8&2"),
            info(r"\?\hid#vid_4098&pid_bee0#8&1"),
            info(r"\?\hid#vid_4098&pid_bee0#8&3"),
        );
        let all = vec![&a, &b, &c];
        let pick = |cfg: serde_json::Value, station| {
            Pick::from_cfg(&cfg, station).choose(&all, None, &[]).map(|i| i.0.path.clone())
        };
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
        let pick =
            |cfg: serde_json::Value, station| Pick::from_cfg(&cfg, station).choose(&all, None, &[]).map(|i| i.0.pid);
        assert_eq!(pick(json!({}), 0), Some(0xBEE1));
        assert_eq!(pick(json!({}), 1), Some(0xBEE0));
        assert_eq!(pick(json!({}), 2), Some(0xBEE2));
        assert_eq!(pick(json!({"role": "right"}), 0), Some(0xBEE2));
        assert_eq!(pick(json!({"role": "C"}), 2), Some(0xBEE0));
        // a role that isn't plugged in waits instead of taking another MFD
        let only_c = vec![&c];
        assert_eq!(Pick::from_cfg(&json!({"role": "L"}), 0).choose(&only_c, None, &[]).map(|i| i.0.pid), None);
        assert!(!Pick::from_cfg(&json!({"role": "L"}), 0).may_use_names());
    }
}
