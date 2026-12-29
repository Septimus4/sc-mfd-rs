//! Button-mapping wizard: walks through every control on the MFD and records which Windows button / axis it sends.
//! Writes the result to config.json.
//!
//! There's always a way out, and it's always on the screen. If the MFD is already mapped, MAP asks before it starts,
//! and BACK (MENU's button) leaves. Once it has started, holding any button around the screen for 3 seconds leaves,
//! with a countdown while you hold. Either way the mapping you had is kept.
use crate::canvas::Surface;
use crate::config::Model;
use crate::core::{Core, Label, Labels, PageId, Req};
use crate::hw::HwEvent;
use crate::pages::{draw_title, Page};
use crate::util;
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Clockwise from the top-left: top row, right column, bottom row, left column.
const OSB_ORDER: [u32; 20] = [6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 5, 4, 3, 2, 1];
const INNER_ORDER: [u32; 16] = [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 4, 3, 2, 1];
const HOLD_CANCEL_S: f64 = 3.0;
const HOLD_SHOWN_S: f64 = 0.6;
const START_OSB: u32 = 13;
const BACK_OSB: u32 = 18;

#[derive(Clone, Copy, PartialEq, Debug)]
enum StepKind {
    Osb,
    Inner,
    Press,
    Knob,
    State,
}

#[derive(Clone, Debug)]
struct Step {
    kind: StepKind,
    action: String,
    prompt: &'static str,
    osb: u32,
}

/// The controls after the buttons, for each MFD: (kind, action, what to do).
type More = (StepKind, &'static str, &'static str);

fn build_steps(model: Option<Model>) -> Vec<Step> {
    use StepKind::*;
    let ddi: &[More] = &[
        (State, "power_off", "TURN THE KNOB AT\nTHE TOP TO OFF"),
        (State, "mode_ngt", "TURN THE KNOB AT\nTHE TOP TO NIGHT"),
        (State, "mode_day", "TURN THE KNOB AT\nTHE TOP TO DAY"),
        (Knob, "brt_up", "TURN THE BRT KNOB UP\n(CLOCKWISE) A FEW CLICKS"),
        (Press, "brt_down", "TURN THE BRT KNOB DOWN\n(ANTI-CLOCKWISE)"),
        (Press, "brt_push", "PUSH THE BRT KNOB IN"),
        (Press, "sym_up", "PREVIOUS PANEL: TURN THE\nCONT KNOB ANTI-CLOCKWISE"),
        (Press, "sym_down", "NEXT PANEL: TURN THE\nCONT KNOB CLOCKWISE"),
        (Press, "profile_next", "NEXT POSITION: PUSH\nTHE CONT KNOB IN"),
    ];
    let ampcd: &[More] = &[
        (State, "mode_ngt", "PUSH THE DAY/NGT\nROCKER DOWN"),
        (State, "mode_day", "PUSH THE DAY/NGT\nROCKER UP"),
        (Knob, "brt_up", "TURN THE BRT KNOB\nUP (CLOCKWISE)"),
        (Press, "brt_down", "TURN THE BRT KNOB DOWN\n(ANTI-CLOCKWISE)"),
        (State, "power_off", "TURN THE BRT\nKNOB TO OFF"),
        (Press, "sym_up", "PUSH THE SYM\nROCKER UP"),
        (Press, "sym_down", "PUSH THE SYM\nROCKER DOWN"),
        (Press, "cont_up", "PUSH THE CONT\nROCKER UP"),
        (Press, "cont_down", "PUSH THE CONT\nROCKER DOWN"),
        (Press, "profile_next", "NEXT POSITION: PUSH\nTHE GAIN ROCKER UP"),
        (Press, "profile_prev", "POSITION BEFORE: PUSH\nTHE GAIN ROCKER DOWN"),
    ];
    let mut steps: Vec<Step> = OSB_ORDER
        .iter()
        .map(|n| Step {
            kind: StepKind::Osb,
            action: format!("osb{n}"),
            prompt: "PRESS THE BUTTON NEXT TO\nTHE FLASHING PUSH LABEL",
            osb: *n,
        })
        .collect();
    let green_only = matches!(model, Some(Model::Ddi | Model::Ampcd));
    steps.extend(INNER_ORDER.iter().filter(|_| !green_only).map(|i| Step {
        kind: StepKind::Inner,
        action: format!("inner{i}"),
        prompt: "NOW PRESS THE INNER BUTTON\nIN THE FLASHING GAP",
        osb: *i,
    }));
    let carrier_ace: &[More] = &[
        (State, "profile_1", "SET THE SIDE PROFILE\nSWITCH TO 1"),
        (State, "profile_2", "SET THE SIDE PROFILE\nSWITCH TO 2"),
        (State, "profile_3", "SET THE SIDE PROFILE\nSWITCH TO 3"),
        (State, "mode_ngt", "SET THE NGT/DAY\nCONTROL TO NGT"),
        (State, "mode_day", "SET THE NGT/DAY\nCONTROL TO DAY"),
        (Knob, "brt_up", "TURN THE BRT KNOB UP\n(CLOCKWISE) A FEW CLICKS"),
        (Press, "brt_down", "TURN THE BRT KNOB DOWN\n(ANTI-CLOCKWISE)"),
        (Press, "brt_push", "PUSH THE BRT KNOB IN"),
        (State, "power_off", "IF THE BRT KNOB HAS AN\nOFF POSITION, TURN IT THERE"),
        (Press, "sym_up", "PUSH THE SYM\nROCKER UP"),
        (Press, "sym_down", "PUSH THE SYM\nROCKER DOWN"),
        (Press, "cont_up", "PUSH THE CONT\nROCKER UP"),
        (Press, "cont_down", "PUSH THE CONT\nROCKER DOWN"),
        (Press, "gain_up", "PUSH THE GAIN\nROCKER UP"),
        (Press, "gain_down", "PUSH THE GAIN\nROCKER DOWN"),
    ];
    let more = match model {
        Some(Model::Ddi) => ddi,
        Some(Model::Ampcd) => ampcd,
        _ => carrier_ace,
    };
    steps.extend(more.iter().map(|(k, a, p)| Step { kind: *k, action: a.to_string(), prompt: p, osb: 0 }));
    steps
}

pub struct MapWizard {
    intro: bool,
    steps: Vec<Step>,
    i: usize,
    buttons: BTreeMap<usize, String>,
    axes: BTreeMap<usize, Json>,
    knob_axis: Option<(usize, bool)>,
    axis_off: Option<f64>,
    done: bool,
    saved: bool,
    msg: String,
    msg_until: f64,
    last: String,
    armed: (Option<&'static str>, f64),
    hold: Option<(usize, f64)>,
    last_unused: Option<usize>,
    base: HashMap<usize, f64>,
}

impl MapWizard {
    pub fn done(&self) -> bool {
        self.done
    }
    pub fn new() -> Self {
        MapWizard {
            intro: false,
            steps: build_steps(None),
            i: 0,
            buttons: BTreeMap::new(),
            axes: BTreeMap::new(),
            knob_axis: None,
            axis_off: None,
            done: false,
            saved: true,
            msg: String::new(),
            msg_until: -1.0,
            last: String::new(),
            armed: (None, -1.0),
            hold: None,
            last_unused: None,
            base: HashMap::new(),
        }
    }

    fn begin_again(&mut self, c: &mut Core, intro: bool) {
        *self = MapWizard::new();
        self.steps = build_steps(c.hw.mfd.as_ref().and_then(|m| m.model()));
        self.intro = intro;
        self.begin(c);
    }

    fn step(&self) -> &Step {
        &self.steps[self.i.min(self.steps.len() - 1)]
    }

    fn osb_btn(&self, n: u32) -> Option<usize> {
        let want = format!("osb{n}");
        self.buttons.iter().find(|(_, a)| **a == want).map(|(b, _)| *b)
    }

    fn ok_btn(&self) -> Option<usize> {
        self.osb_btn(18)
    }

    fn osbs_done(&self) -> bool {
        self.done || self.step().kind != StepKind::Osb
    }

    /// CNCL (OSB 20) and RSTR (OSB 16) work once the green buttons are mapped.
    fn command(&self, b: usize) -> Option<&'static str> {
        if !self.osbs_done() {
            return None;
        }
        if self.osb_btn(20) == Some(b) {
            Some("cancel")
        } else if self.osb_btn(16) == Some(b) {
            Some("restart")
        } else {
            None
        }
    }

    fn run(&mut self, c: &mut Core, cmd: &str) {
        if cmd == "cancel" {
            c.req.push(Req::CancelMapping);
        } else {
            self.begin_again(c, false);
            c.popup_text("MAPPING RESTARTED", 1.5);
        }
    }

    fn flash(&mut self, c: &Core, text: &str) {
        self.msg = text.to_string();
        self.msg_until = c.t + 2.5;
    }

    fn begin(&mut self, c: &mut Core) {
        self.last_unused = None;
        self.base = match &c.hw.mfd {
            Some(m) => (0..m.axes).map(|a| (a, c.hw.axis(a))).collect(),
            None => HashMap::new(),
        };
        if self.step().action == "brt_down" && self.knob_axis.is_some() {
            self.next(c); // an analog knob needs no second direction
        }
    }

    fn next(&mut self, c: &mut Core) {
        self.i += 1;
        if self.i >= self.steps.len() {
            self.finish(c);
        } else {
            self.begin(c);
        }
    }

    /// The finished mapping, for the App to put in the settings and save (it does that on FinishMapping too, but the
    /// mapping is used straight away).
    pub fn result(&self) -> (Json, Json, Option<f64>) {
        let buttons: Map<String, Json> = self.buttons.iter().map(|(b, a)| ((b + 1).to_string(), json!(a))).collect();
        let axes: Map<String, Json> = self.axes.iter().map(|(a, m)| ((a + 1).to_string(), m.clone())).collect();
        (Json::Object(buttons), Json::Object(axes), self.axis_off.map(|v| (v * 1000.0).round() / 1000.0))
    }

    fn finish(&mut self, c: &mut Core) {
        self.i = self.steps.len() - 1;
        self.done = true;
        let (buttons, axes, off) = self.result();
        c.cfg["controls"]["buttons"] = buttons;
        c.cfg["controls"]["axes"] = axes;
        c.cfg["controls"]["mapped"] = json!(true);
        if let Some(off) = off {
            c.cfg["brightness"]["axis_off_threshold"] = json!(off);
        }
        // if it can't be saved, the new mapping still works until the app closes
        self.saved = c.save_config();
        let cfg = c.cfg.clone();
        c.hw.use_cfg(&cfg);
    }

    fn button(&mut self, c: &mut Core, b: usize) {
        if self.done {
            if Some(b) == self.ok_btn() {
                c.req.push(Req::FinishMapping);
            } else if Some(b) == self.osb_btn(16) {
                self.run(c, "restart");
            }
            return;
        }
        if let Some(cmd) = self.command(b) {
            if self.armed.0 == Some(cmd) && c.t < self.armed.1 {
                self.armed = (None, -1.0);
                self.run(c, cmd);
            } else {
                self.armed = (Some(cmd), c.t + 3.0);
                self.flash(c, &format!("PRESS AGAIN TO {}", if cmd == "cancel" { "CANCEL" } else { "START OVER" }));
            }
            return;
        }
        let st = self.step().clone();
        if st.kind != StepKind::Osb && Some(b) == self.ok_btn() {
            self.ok(c, &st);
            return;
        }
        if let Some(a) = self.buttons.get(&b) {
            if st.kind != StepKind::State {
                let text = format!("BUTTON {} IS ALREADY\n{}", b + 1, a.to_uppercase());
                self.flash(c, &text);
            }
            return;
        }
        if st.kind == StepKind::State {
            self.last_unused = Some(b);
            return;
        }
        self.buttons.insert(b, st.action.clone());
        self.next(c);
    }

    /// OK/SKIP pressed (the MENU button).
    fn ok(&mut self, c: &mut Core, st: &Step) {
        let connected = c.hw.mfd.clone();
        if st.kind == StepKind::Inner {
            while self.i + 1 < self.steps.len() && self.steps[self.i + 1].kind == StepKind::Inner {
                self.i += 1;
            }
        } else if let (StepKind::State, Some(joy)) = (st.kind, connected) {
            if let (true, Some((a, inv))) = (st.action == "power_off", self.knob_axis) {
                let v01 = (c.hw.axis(a) + 1.0) / 2.0;
                self.axis_off = Some(((if inv { 1.0 - v01 } else { v01 }) + 0.03).min(0.5));
            } else {
                let mut pick = self.last_unused;
                if pick.is_none() {
                    let ok = self.ok_btn();
                    let held: Vec<usize> = (0..joy.buttons)
                        .filter(|b| c.hw.held(*b) && !self.buttons.contains_key(b) && Some(*b) != ok)
                        .collect();
                    if held.len() > 1 {
                        self.flash(c, "MORE THAN ONE SWITCH IS ON\nMOVE IT AWAY AND BACK, THEN OK");
                        return;
                    }
                    pick = held.first().copied();
                }
                if let Some(pick) = pick {
                    self.buttons.insert(pick, st.action.clone());
                }
            }
        }
        self.next(c);
    }

    fn markers(&self, c: &Core, prefix: &str, count: u32, target: u32) -> Labels {
        let blink = (c.t * 2.5).rem_euclid(1.0) < 0.65;
        let mapped: BTreeSet<&String> = self.buttons.values().collect();
        (1..=count)
            .map(|n| {
                let l = if n == target {
                    Label::lit("PUSH", blink)
                } else if mapped.contains(&format!("{prefix}{n}")) {
                    Label::full("OK", false, "dim")
                } else {
                    Label::full("·", false, "dim")
                };
                (n, l)
            })
            .collect()
    }

    fn draw_summary(&self, c: &Core, s: &mut Surface) {
        let p = &c.paint;
        let w = s.w as f64;
        let acts: BTreeSet<&str> = self.buttons.values().map(|s| s.as_str()).collect();
        let osbs = acts.iter().filter(|a| a.starts_with("osb")).count();
        let inner = acts.iter().filter(|a| a.starts_with("inner")).count();
        let brt = if self.knob_axis.is_some() {
            "ANALOG AXIS"
        } else if acts.contains("brt_up") {
            "ENCODER"
        } else {
            "NOT FOUND"
        };
        let off = if acts.contains("power_off") {
            "SWITCH"
        } else if self.knob_axis.is_some() {
            "KNOB POSITION"
        } else {
            "BRT AT ZERO"
        };
        let prof: Vec<String> = (1..=3)
            .map(|i| if acts.contains(format!("profile_{i}").as_str()) { i.to_string() } else { "-".into() })
            .collect();
        let yes = |b: bool| if b { "YES" } else { "NO" }.to_string();
        let rows = [
            ("OSB BUTTONS", osbs.to_string()),
            ("INNER BUTTONS", inner.to_string()),
            ("BRT KNOB", brt.to_string()),
            ("KNOB PUSH", yes(acts.contains("brt_push"))),
            ("OFF", off.to_string()),
            ("NGT/DAY", yes(acts.contains("mode_ngt") || acts.contains("mode_day"))),
            ("PROFILE SW", if acts.contains("profile_next") { "BUTTON".into() } else { prof.join(" ") }),
        ];
        if self.saved {
            p.text(s, "MAPPING SAVED", (w / 2.0, w * 0.26), 26.0, "fg", "center", 0);
        } else {
            p.text(s, "MAPPING NOT SAVED", (w / 2.0, w * 0.24), 26.0, "warn", "center", 0);
            p.text(
                s,
                "IT WORKS UNTIL THE APP CLOSES. REDO TO TRY AGAIN",
                (w / 2.0, w * 0.295),
                16.0,
                "warn",
                "center",
                0,
            );
        }
        let mut y = w * 0.36;
        for (k, v) in rows {
            p.text(s, k, (w * 0.25, y), 20.0, "dim", "midleft", 0);
            p.text(s, &v, (w * 0.75, y), 20.0, "fg", "midright", 0);
            y += w * 0.05;
        }
        p.text(
            s,
            "CHECK IT ON THE TEST PAGE\nPRESS DONE, OR REDO TO START OVER",
            (w / 2.0, w * 0.76),
            18.0,
            "dim",
            "center",
            0,
        );
    }
}

impl Page for MapWizard {
    fn osb_ticks(&self) -> bool {
        false
    }
    fn menu_button(&self) -> bool {
        false
    }
    fn raw_input(&self) -> bool {
        true
    }
    fn exclusive(&self) -> bool {
        true
    }
    fn force_on(&self) -> bool {
        true
    }
    fn transient(&self) -> bool {
        true
    }

    fn on_enter(&mut self, c: &mut Core) {
        let mapped = util::truthy(&c.cfg["controls"]["mapped"]);
        self.begin_again(c, mapped);
    }

    fn update(&mut self, c: &mut Core, _dt: f64) {
        if let Some((b, since)) = self.hold {
            if c.t - since >= HOLD_CANCEL_S {
                self.hold = None;
                if c.hw.held(b) {
                    c.req.push(Req::CancelMapping);
                }
            }
        }
    }

    fn on_raw(&mut self, c: &mut Core, e: &HwEvent) {
        match e {
            HwEvent::Button(b, down) => {
                let (b, down) = (*b, *down);
                self.last = format!("LAST: BUTTON {} {}", b + 1, if down { "DOWN" } else { "UP" });
                if !down {
                    if self.hold.map(|h| h.0 == b).unwrap_or(false) {
                        self.hold = None;
                    }
                    return;
                }
                if self.intro {
                    let act = c.hw.button_action(b);
                    if act.as_deref() == Some(&format!("osb{BACK_OSB}")) {
                        c.req.push(Req::Goto(PageId::Menu));
                    } else if act.as_deref() == Some(&format!("osb{START_OSB}")) {
                        self.begin_again(c, false);
                    }
                    return;
                }
                self.button(c, b);
                let grabs =
                    self.buttons.get(&b).map(|a| a.starts_with("osb") || a.starts_with("inner")).unwrap_or(false);
                if c.page == PageId::Map
                    && grabs
                    && !c.req.iter().any(|r| matches!(r, Req::CancelMapping | Req::FinishMapping))
                {
                    self.hold = Some((b, c.t));
                }
            }
            HwEvent::Axis(a, v) if !self.done => {
                let (a, v) = (*a, *v);
                let base = *self.base.entry(a).or_insert(v);
                if (v - base).abs() > 0.1 {
                    self.last = format!("LAST: AXIS {} {v:+.2}", a + 1);
                }
                if self.step().kind == StepKind::Knob && (v - base).abs() > 0.3 {
                    let inv = v < base;
                    self.axes.insert(a, json!({"action": "brightness", "invert": inv}));
                    self.knob_axis = Some((a, inv));
                    self.next(c);
                }
            }
            _ => {}
        }
    }

    fn labels(&self, c: &Core) -> Labels {
        if self.intro {
            return Labels::from([(START_OSB, Label::new("START")), (BACK_OSB, Label::lit("BACK", true))]);
        }
        if self.done {
            return Labels::from([(18, Label::lit("DONE", true)), (16, Label::new("REDO"))]);
        }
        let st = self.step();
        if st.kind == StepKind::Osb {
            return self.markers(c, "osb", 20, st.osb);
        }
        let armed = if c.t < self.armed.1 { self.armed.0 } else { None };
        let mut out = Labels::from([
            (20, Label::full("CNCL", armed == Some("cancel"), if armed == Some("cancel") { "warn" } else { "fg" })),
            (16, Label::full("RSTR", armed == Some("restart"), if armed == Some("restart") { "warn" } else { "fg" })),
        ]);
        if st.kind != StepKind::Inner {
            out.insert(18, Label::lit(if st.kind == StepKind::State { "OK" } else { "SKIP" }, true));
        }
        out
    }

    fn inner_labels(&self, c: &Core) -> Labels {
        if !self.done && self.step().kind == StepKind::Inner {
            return self.markers(c, "inner", 16, self.step().osb);
        }
        Labels::new()
    }

    fn draw(&self, c: &Core, s: &mut Surface) {
        let p = &c.paint;
        let w = s.w as f64;
        draw_title(c, s, "BUTTON MAPPING");
        if self.intro {
            p.text(
                s,
                "THIS TEACHES THE APP EVERY BUTTON,\nSWITCH AND KNOB ON THE MFD AGAIN,\nONE AT A TIME",
                (w / 2.0, w * 0.30),
                22.0,
                "fg",
                "center",
                0,
            );
            p.text(
                s,
                "ONLY NEEDED IF BUTTONS DO THE WRONG THING.\nIF THE LABELS JUST DON'T LINE UP, USE CAL INSTEAD",
                (w / 2.0, w * 0.44),
                17.0,
                "dim",
                "center",
                0,
            );
            p.text(
                s,
                "YOU KEEP THE MAPPING YOU HAVE NOW\nUNTIL THE LAST STEP IS DONE",
                (w / 2.0, w * 0.56),
                20.0,
                "fg",
                "center",
                0,
            );
            p.text(s, "PRESS START TO BEGIN, OR BACK TO LEAVE", (w / 2.0, w * 0.70), 20.0, "dim", "center", 0);
            return;
        }
        if self.done {
            self.draw_summary(c, s);
            return;
        }
        if c.hw.mfd.is_none() {
            p.text(
                s,
                "MFD NOT CONNECTED\n\nPLUG IN THE MFD'S USB CABLE",
                (w / 2.0, w * 0.45),
                22.0,
                "warn",
                "center",
                0,
            );
            return;
        }
        let st = self.step();
        p.text(
            s,
            &format!("STEP {} / {}", self.i + 1, self.steps.len()),
            (w / 2.0, w * 0.22),
            18.0,
            "dim",
            "center",
            0,
        );
        p.text(s, st.prompt, (w / 2.0, w * 0.40), 26.0, "fg", "center", 0);
        let hint = if st.action == "power_off" {
            "THEN PRESS OK\n\nKNOB SPINS FREELY WITH NO OFF STOP?\nJUST PRESS OK - THE KNOB PUSH SWITCHES OFF"
        } else if st.kind == StepKind::State {
            "THEN PRESS OK\n\nNO BUTTON FOR THIS POSITION? JUST PRESS OK"
        } else if st.kind == StepKind::Inner {
            "NO INNER BUTTONS? PRESS THE OUTER\nBOTTOM-CENTRE (MENU) BUTTON\nTO SKIP ALL OF THEM"
        } else if st.kind != StepKind::Osb {
            "NO SUCH CONTROL? PRESS SKIP"
        } else {
            "BUTTONS ARE MAPPED CLOCKWISE\nFROM THE TOP LEFT\n\nMARKER A LITTLE OFF? PRESS THE NEAREST\nBUTTON - LINE THEM UP IN CAL AFTERWARDS"
        };
        p.text(s, hint, (w / 2.0, w * 0.57), 17.0, "dim", "center", 0);
        if c.t < self.msg_until {
            p.text(s, &self.msg, (w / 2.0, w * 0.69), 20.0, "warn", "center", 0);
        }
        p.text(s, &self.last, (w / 2.0, w * 0.75), 16.0, "dim", "center", 0);
        let held = self.hold.map(|h| c.t - h.1).unwrap_or(0.0);
        if held >= HOLD_SHOWN_S {
            let left = ((HOLD_CANCEL_S - held - 1e-6).ceil() as i64).max(1);
            p.text(s, &format!("KEEP HOLDING TO LEAVE  {left}"), (w / 2.0, w * 0.82), 22.0, "warn", "center", 0);
        } else {
            p.text(
                s,
                "TO LEAVE: HOLD ANY BUTTON AROUND\nTHE SCREEN FOR 3 SECONDS",
                (w / 2.0, w * 0.82),
                17.0,
                "fg",
                "center",
                0,
            );
        }
    }
}
