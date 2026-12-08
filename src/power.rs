//! When the MFD (screen and button lights) should be on. Automatic: on from Star Citizen's menu until it closes. By
//! hand (knob push or tray menu): takes priority until Star Citizen next starts or closes.
use crate::gamelog::GameLogState;
use crate::{procs, util};
use std::sync::{Arc, Mutex};

pub const MENU_WAIT_S: f64 = 120.0;
pub const LOG_EARLY_S: f64 = 2.0;

/// Has this run of Star Citizen reached its menu? Returns why it counts as reached, or None.
pub fn reached_menu(
    now: f64,
    started_at: Option<f64>,
    seen_at: Option<f64>,
    game_log: &GameLogState,
) -> Option<String> {
    if game_log.menu_at.is_some() {
        let this_run = match started_at {
            None => !game_log.quit,
            Some(s) => game_log.started_at.unwrap_or(0.0) >= s - LOG_EARLY_S,
        };
        if this_run {
            return Some("its menu is up".into());
        }
    }
    if now - started_at.or(seen_at).unwrap_or(now) >= MENU_WAIT_S {
        return Some(format!("it has been running for {MENU_WAIT_S:.0} s or more"));
    }
    None
}

/// Just the rules: no hardware and no clock of its own. Times are in seconds.
#[derive(Clone, Debug)]
pub struct PowerRules {
    pub auto: bool,
    pub down_on_close: bool,
    pub off_after_min: f64,
    pub wake_min: f64,
    pub game: Option<bool>,
    pub manual: Option<bool>,
    pub until: f64,
    pub showing: bool,
    pub on: bool,
}

impl PowerRules {
    pub fn new(auto: bool, off_after_min: f64, wake_min: f64, now: f64, awake: bool, down_on_close: bool) -> Self {
        PowerRules {
            auto,
            down_on_close,
            off_after_min,
            wake_min,
            game: None,
            manual: if auto { None } else { Some(true) },
            until: if awake { now + wake_min * 60.0 } else { now },
            showing: false,
            on: awake || !auto,
        }
    }

    pub fn update(&mut self, now: f64, game: Option<bool>) -> bool {
        if let Some(g) = game {
            if Some(g) != self.game {
                let closed = self.game == Some(true);
                self.game = Some(g);
                if self.auto {
                    if g {
                        self.manual = None;
                    } else if closed {
                        let stays = self.on && !self.down_on_close;
                        self.until = if stays { now + self.off_after_min * 60.0 } else { now };
                        self.manual = None;
                    }
                }
            }
        }
        self.on = self.decide(now);
        self.on
    }

    pub fn show(&mut self, showing: bool, now: f64) {
        if self.showing && !showing && self.manual.is_none() {
            self.until = self.until.max(now + self.wake_min * 60.0);
        }
        self.showing = showing;
        self.on = self.decide(now);
    }

    /// Any MFD button except the knob push. True = it turned the MFD on.
    pub fn button(&mut self, now: f64) -> bool {
        if !self.auto || self.game == Some(true) || self.manual.is_some() {
            return false;
        }
        let woke = !self.on;
        self.until = self.until.max(now + self.wake_min * 60.0);
        self.on = true;
        woke
    }

    pub fn toggle(&mut self, now: f64) {
        let on = !self.on;
        self.set(on, now);
    }

    pub fn set(&mut self, on: bool, now: f64) {
        let game = self.game == Some(true);
        if self.auto && !game && !on {
            self.manual = None;
            self.until = now;
        } else if self.auto && game && on {
            self.manual = None;
        } else {
            self.manual = Some(on);
        }
        self.on = on;
    }

    pub fn set_auto(&mut self, auto: bool, now: f64) {
        self.auto = auto;
        if auto {
            self.manual = None;
            self.until = if self.on { now + self.wake_min * 60.0 } else { now };
        } else {
            self.manual = Some(self.on);
        }
        self.on = self.decide(now);
    }

    pub fn set_times(&mut self, now: f64, off_after_min: Option<f64>, wake_min: Option<f64>) {
        if let Some(o) = off_after_min {
            self.off_after_min = o;
        }
        if let Some(w) = wake_min {
            self.wake_min = w;
        }
        if self.auto && self.game != Some(true) && self.manual.is_none() && self.on {
            let m = off_after_min.filter(|x| *x != 0.0).or(wake_min).unwrap_or(0.0);
            self.until = now + m * 60.0;
        }
    }

    fn decide(&self, now: f64) -> bool {
        if self.showing {
            return true;
        }
        if let Some(m) = self.manual {
            return m;
        }
        self.game == Some(true) || now < self.until
    }

    pub fn describe(&self, now: f64) -> String {
        if self.on {
            if self.showing {
                return "On: showing the editor's preview".into();
            }
            if self.manual == Some(true) {
                return "On until you turn it off".into();
            }
            if self.game == Some(true) {
                return "On: Star Citizen is running".into();
            }
            let minutes = (((self.until - now) / 60.0).ceil()).max(1.0);
            return format!("On: turns off in {minutes:.0} min");
        }
        if self.manual == Some(false) {
            return "Off: push the knob to turn it on".into();
        }
        "Off: press any MFD button to turn it on".into()
    }
}

#[derive(Default, Clone, Debug)]
pub struct Watch {
    pub session: u64,
    pub started_at: Option<f64>,
    pub seen_at: Option<f64>,
    pub running: Option<bool>,
    missed: u32,
}

/// Checks every couple of seconds whether Star Citizen is running. Clones share the same watch (one per app, however
/// many MFDs).
#[derive(Clone)]
pub struct GameWatch {
    pub st: Arc<Mutex<Watch>>,
}

impl GameWatch {
    pub const EVERY_S: f64 = 2.0;
    pub const MISSES: u32 = 2;

    pub fn new() -> Self {
        GameWatch { st: Arc::new(Mutex::new(Watch::default())) }
    }

    pub fn poll_once(st: &Mutex<Watch>) {
        let found = procs::sc_running();
        let started = if found == Some(true) { procs::sc_started_at() } else { None };
        let Some(found) = found else { return };
        let mut w = st.lock().unwrap();
        if found {
            w.missed = 0;
            let restarted = matches!((started, w.started_at), (Some(a), Some(b)) if a != b);
            if w.running != Some(true) || restarted {
                w.started_at = None;
                w.seen_at = Some(util::now());
                w.session += 1;
            }
            w.started_at = started.or(w.started_at);
            w.running = Some(true);
        } else {
            w.missed += 1;
            if w.running.is_none() || w.missed >= Self::MISSES {
                w.running = Some(false);
            }
        }
    }

    pub fn start(&self) {
        let st = self.st.clone();
        Self::poll_once(&st);
        std::thread::Builder::new()
            .name("game watch".into())
            .spawn(move || loop {
                util::sleep(Self::EVERY_S);
                Self::poll_once(&st);
            })
            .ok();
    }

    pub fn get(&self) -> Watch {
        self.st.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules() {
        let mut p = PowerRules::new(true, 1.0, 1.0, 0.0, false, true);
        assert!(!p.update(0.0, Some(false)));
        assert!(p.button(1.0));
        assert!(p.update(2.0, Some(false)));
        assert!(!p.update(62.0, Some(false)));
        assert!(p.update(70.0, Some(true)));
        assert!(!p.update(80.0, Some(false)));
    }
}
