//! Startup animation: the picture comes on like an old CRT.
//!
//! A dot warms up in the middle, stretches into a glowing line, and the line opens into the page. The page then
//! settles: a small bounce while the glow and scan lines fade. Collapse plays it the other way, when the ship's power
//! goes off. PowerDown is that collapse without the picture coming back, for the MFD turning itself off when Star
//! Citizen closes.
use crate::canvas::{Blend, Rect, Rgb, Surface};
use crate::render::BASE;

const DOT_S: f64 = 0.35;
const LINE_S: f64 = 0.30;
const OPEN_S: f64 = 0.45;
const SETTLE_S: f64 = 0.60;
const OPEN_AT: f64 = DOT_S + LINE_S;
const SETTLE_AT: f64 = OPEN_AT + OPEN_S;
const TOTAL_S: f64 = SETTLE_AT + SETTLE_S;
const SCREEN_WAIT_S: f64 = 5.0;
const MAX_STEP_S: f64 = 0.05;
const BEAM_REACH_PX: f64 = 70.0;
const DOT_SIZE: f64 = 1.6;
const BOUNCE: f64 = 0.025;
const WASH: f64 = 0.14;
const SCAN_STEP_PX: f64 = 4.0;
const SCAN_DARK: f64 = 0.35;

const SQUEEZE_S: f64 = 0.22;
const SHRINK_S: f64 = 0.18;
const FADE_S: f64 = 0.30;
const DARK_S: f64 = 0.15;
const BACK_S: f64 = 0.35;
const SHRINK_AT: f64 = SQUEEZE_S;
const FADE_AT: f64 = SHRINK_AT + SHRINK_S;
const BACK_AT: f64 = FADE_AT + FADE_S + DARK_S;
const COLLAPSE_S: f64 = BACK_AT + BACK_S;
const POWER_DOWN_S: f64 = BACK_AT;

fn smooth(p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

pub fn dim(surf: &mut Surface, level: f64) {
    let m = (255.0 * level).round().clamp(0.0, 255.0) as u8;
    surf.fill_blend((m, m, m), None, Blend::Mult);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Startup,
    Collapse,
    PowerDown,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Stage {
    Wait,
    Play,
}

pub struct Crt {
    pub kind: Kind,
    stage: Option<Stage>,
    t: f64,
    delay: f64,
    waited: f64,
    key: Option<(i32, Rgb)>,
    spot: Surface,
    strip: Surface,
}

impl Crt {
    pub fn new(kind: Kind) -> Crt {
        Crt {
            kind,
            stage: None,
            t: 0.0,
            delay: 0.0,
            waited: 0.0,
            key: None,
            spot: Surface::new(1, 1),
            strip: Surface::new(1, 1),
        }
    }

    pub fn active(&self) -> bool {
        self.stage.is_some()
    }

    /// The page is visible in this part of the animation, so it has to be drawn.
    pub fn shows_page(&self) -> bool {
        if self.stage != Some(Stage::Play) {
            return false;
        }
        match self.kind {
            Kind::Startup => self.t >= OPEN_AT,
            _ => self.t < SHRINK_AT || self.t >= BACK_AT,
        }
    }

    /// delay: seconds to stay black after the screen says it's on, while it lights up.
    pub fn start(&mut self, delay: f64) {
        self.t = 0.0;
        if self.kind == Kind::Startup {
            self.stage = Some(Stage::Wait);
            self.delay = delay;
            self.waited = 0.0;
        } else {
            self.stage = Some(Stage::Play);
        }
    }

    pub fn stop(&mut self) {
        self.stage = None;
    }

    fn ends_at(&self) -> f64 {
        match self.kind {
            Kind::Startup => TOTAL_S,
            Kind::Collapse => COLLAPSE_S,
            Kind::PowerDown => POWER_DOWN_S,
        }
    }

    pub fn update(&mut self, dt: f64, screen_on: bool) {
        match self.stage {
            Some(Stage::Wait) => {
                self.waited += dt;
                if screen_on || self.waited >= SCREEN_WAIT_S {
                    self.delay -= dt;
                    if self.delay <= 0.0 {
                        self.stage = Some(Stage::Play);
                    }
                }
            }
            Some(Stage::Play) => {
                self.t += dt.min(MAX_STEP_S);
                if self.t >= self.ends_at() {
                    self.stage = None;
                }
            }
            None => {}
        }
    }

    /// area: the visible square. page: the finished page at that size (None when not shows_page). level: the
    /// display brightness, which the page already has.
    pub fn draw(&mut self, panel: &mut Surface, area: Rect, page: Option<&Surface>, color: Rgb, level: f64) {
        if self.stage != Some(Stage::Play) {
            return;
        }
        let size = area.w;
        let k = size as f64 / BASE;
        let (cx, cy) = area.center();
        self.make_beam(size, color);
        let clip = panel.clip;
        panel.set_clip(Some(area));
        let t = self.t;
        if self.kind == Kind::Startup {
            if t < DOT_S {
                let p = smooth(t / DOT_S);
                self.draw_dot(panel, cx, cy, DOT_SIZE * (0.3 + 0.7 * p), level * p);
            } else if t < OPEN_AT {
                let p = smooth((t - DOT_S) / LINE_S);
                self.draw_dot(panel, cx, cy, DOT_SIZE, level * (1.0 - p));
                self.draw_line(panel, cx, cy, p * size as f64 / 2.0, level * (4.0 * p).min(1.0));
            } else if let Some(page) = page {
                let opened = smooth((t - OPEN_AT) / OPEN_S);
                let settled = ((t - SETTLE_AT) / SETTLE_S).max(0.0);
                let fade = (1.0 - settled).powi(2);
                let bounce = 1.0 + BOUNCE * (3.0 * std::f64::consts::PI * settled).sin() * fade;
                let height = 2.max((4.0 * k).round() as i32).max((size as f64 * opened * bounce).round() as i32);
                let mut band = page.smoothscale(size, height);
                dim(&mut band, 0.4 + 0.6 * (t - OPEN_AT) / (OPEN_S + SETTLE_S));
                let wash = (WASH + 0.5 * (1.0 - opened).powi(2)) * fade * level;
                band.fill_blend(scaled(color, wash), None, Blend::Add);
                let top = cy - height / 2;
                panel.blit(&band, area.x, top, Blend::Copy);
                draw_scan_lines(panel, area, k, SCAN_DARK * fade);
                for y in [top, top + height] {
                    self.draw_line(panel, cx, y, size as f64 / 2.0, level * 0.5 * (1.0 - opened));
                }
            }
        } else if t < SHRINK_AT {
            if let Some(page) = page {
                let p = smooth(t / SQUEEZE_S);
                let height = 2.max((4.0 * k).round() as i32).max((size as f64 * (1.0 - p)).round() as i32);
                let mut band = page.smoothscale(size, height);
                band.fill_blend(scaled(color, WASH * 3.0 * p * level), None, Blend::Add);
                panel.blit(&band, area.x, cy - height / 2, Blend::Copy);
                draw_scan_lines(panel, area, k, SCAN_DARK * p);
                self.draw_line(panel, cx, cy, size as f64 / 2.0, level * p);
            }
        } else if t < FADE_AT {
            let p = smooth((t - SHRINK_AT) / SHRINK_S);
            self.draw_line(panel, cx, cy, (1.0 - p) * size as f64 / 2.0, level);
            self.draw_dot(panel, cx, cy, DOT_SIZE * p, level * p);
        } else if t < BACK_AT - DARK_S {
            let p = smooth((t - FADE_AT) / FADE_S);
            self.draw_dot(panel, cx, cy, DOT_SIZE * (1.0 - 0.7 * p), level * (1.0 - p));
        } else if t >= BACK_AT {
            if let Some(page) = page {
                let mut back = page.clone();
                dim(&mut back, smooth((t - BACK_AT) / BACK_S));
                panel.blit(&back, area.x, area.y, Blend::Copy);
            }
        }
        panel.clip = clip;
    }

    /// Glowing dot, and a one-pixel-wide slice of the line. Only remade if the size or color changes.
    fn make_beam(&mut self, size: i32, color: Rgb) {
        if self.key == Some((size, color)) {
            return;
        }
        self.key = Some((size, color));
        let k = size as f64 / BASE;
        let reach = 2.max((BEAM_REACH_PX * k).round() as i32);
        let shade = |d: f64| -> Rgb {
            let hot = (-(d / (2.2 * k)).powi(2)).exp();
            let glow = 0.55 * (-(d / (9.0 * k)).powi(2)).exp() + 0.18 * (-d / (22.0 * k)).exp();
            let f =
                |c: u8| ((c as f64 * (hot + glow).min(1.0) + (255.0 - c as f64) * 0.75 * hot).round()).min(255.0) as u8;
            (f(color.0), f(color.1), f(color.2))
        };
        self.spot = Surface::new(2 * reach + 1, 2 * reach + 1);
        self.strip = Surface::new(1, 2 * reach + 1);
        for d in (0..=reach).rev() {
            let c = shade(d as f64);
            self.spot.draw_circle(c, (reach as f64, reach as f64), d as f64 + 0.5, 0);
            for y in [reach - d, reach + d] {
                self.strip.put(0, y, crate::canvas::pack(c));
            }
        }
    }

    fn draw_dot(&self, panel: &mut Surface, cx: i32, cy: i32, scale: f64, level: f64) {
        if level <= 0.0 {
            return;
        }
        let side = 3.max((self.spot.w as f64 * scale).round() as i32);
        let mut dot = self.spot.smoothscale(side, side);
        dim(&mut dot, level);
        panel.blit(&dot, cx - side / 2, cy - side / 2, Blend::Add);
    }

    /// A line with round ends, half px to each side of the middle.
    fn draw_line(&self, panel: &mut Surface, cx: i32, cy: i32, half: f64, level: f64) {
        if level <= 0.0 {
            return;
        }
        let half = half.round() as i32;
        let reach = self.spot.w / 2;
        let (width, height) = (2 * half + 1, 2 * reach + 1);
        let mut line = Surface::new(width + 2 * reach, height);
        line.blit_area(&self.spot, 0, 0, Rect::new(0, 0, reach, height), Blend::Copy);
        line.blit(&self.strip.scale(width, height), reach, 0, Blend::Copy);
        line.blit_area(&self.spot, reach + width, 0, Rect::new(reach + 1, 0, reach, height), Blend::Copy);
        dim(&mut line, level);
        panel.blit(&line, cx - half - reach, cy - reach, Blend::Add);
    }
}

fn scaled(c: Rgb, k: f64) -> Rgb {
    let f = |v: u8| (v as f64 * k).round().clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

fn draw_scan_lines(panel: &mut Surface, area: Rect, k: f64, dark: f64) {
    if dark < 0.01 {
        return;
    }
    let m = (255.0 * (1.0 - dark)).round() as u8;
    let step = 2.max((SCAN_STEP_PX * k).round() as i32);
    let mut y = area.y;
    while y < area.bottom() {
        panel.fill_blend((m, m, m), Some(Rect::new(area.x, y, area.w, step / 2)), Blend::Mult);
        y += step;
    }
}
