//! Smooth shapes for the FLY, SHIP and FIGHT views: icons, arcs, rounded tiles and lines, all anti-aliased. (canvas.rs
//! draws its shapes with hard edges.) An icon is worked out once for each size and kept.
use crate::canvas::{Rect, Rgb, Surface};
use crate::render::{rnd, Mask, Painter};
use std::collections::HashMap;
use std::rc::Rc;

/// Icons: (name, the width of its square, its outline as an SVG path, with "O x y r" for a circle). The two ships are
/// drawn around their middle instead.
const SHAPES: &[(&str, f64, &str)] = &[
    ("gear", 24.0, "M8 3h8M12 3v7M12 10l-3.5 4M12 10l3.5 4O12 17.5 3.8"),
    ("vtol", 24.0, "M4 20.5h16M8 16V5M4.5 8.5L8 5l3.5 3.5M16 16V5M12.5 8.5L16 5l3.5 3.5"),
    ("xfrm", 24.0, "M12 3v18M12 8L3 14.5v3.5l9-3.5M12 8l9 6.5v3.5l-9-3.5"),
    ("dock", 24.0, "M2.5 12H8M21.5 12H16M8 6v12M16 6v12M11 9.5v5M13 9.5v5"),
    ("atc", 24.0, "M12 12.5V21M8 21h8M7.3 14.7a6.6 6.6 0 0 1 0-9.4M16.7 5.3a6.6 6.6 0 0 1 0 9.4O12 10 2"),
    ("qt", 24.0, "M3.5 5.5L10 12l-6.5 6.5M10.5 5.5L17 12l-6.5 6.5M20.5 5v14"),
    ("nav", 24.0, "O12 12 9M16 8l-2.3 5.7L8 16l2.3-5.7z"),
    ("accept", 24.0, "M4 12.5l5.5 5.5L20 6.5"),
    ("lights", 24.0, "M11 5.5H9a6.5 6.5 0 0 0 0 13h2zM14.5 7l6-2M14.5 12H21M14.5 17l6 2"),
    ("eye", 24.0, "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12zO12 12 3"),
    ("doors", 24.0, "M3 21h18M5.5 21V3.5H14V21M14 6.5l5 2V21M11 12v1.5"),
    ("lock", 24.0, "M5 11h14v9.5H5zM8 11V8a4 4 0 0 1 8 0v3"),
    ("repair", 24.0, "M20.5 6l-4 3.5L14 7l3.5-4a5.5 5.5 0 0 0-6.5 7.5L3.5 18 6 20.5l7.5-7.5A5.5 5.5 0 0 0 20.5 6z"),
    ("eject", 24.0, "M4.5 15L12 4.5 19.5 15zM4.5 20h15"),
    ("wpn", 24.0, "O12 12 6.5M12 2v6.5M12 15.5V22M2 12h6.5M15.5 12H22"),
    ("thr", 24.0, "M7.5 3.5h9L19 11H5zM8 14.5l-1 4M12 14.5V21M16 14.5l1 4"),
    ("shield", 24.0, "M12 2.8l8 3V12c0 4.6-3.2 7.7-8 9.2C7.2 19.7 4 16.6 4 12V5.8z"),
    ("power", 24.0, "M12 3v8.5M7 6a8.3 8.3 0 1 0 10 0"),
    ("ready", 24.0, "M13.5 2.5L5 13.5h6L10 21.5 19 10h-6z"),
    ("plus", 24.0, "M12 5v14M5 12h14"),
    ("minus", 24.0, "M5 12h14"),
    (
        "decoy",
        24.0,
        "M12 2.5v5M12 16.5v5M2.5 12h5M16.5 12h5M5.3 5.3l3.5 3.5M15.2 15.2l3.5 3.5M18.7 5.3l-3.5 3.5M8.8 15.2l-3.5 3.5",
    ),
    ("noise", 24.0, "M2.5 12H5l2-5.5 3.2 13L13.5 4l3 12 1.8-4h3.2"),
    ("gimbal", 24.0, "O12 12 3.2M9 5l3-3 3 3M9 19l3 3 3-3M5 9l-3 3 3 3M19 9l3 3-3 3"),
    ("stagger", 24.0, "M3 6.5h8M8 12h8M13 17.5h8"),
    ("turret", 24.0, "M4 20.5h16M7.5 20.5V16a4.5 4.5 0 0 1 9 0v4.5M13.5 12L20 4.5"),
    ("timer", 24.0, "O12 13.5 7.5M12 9.5v4l2.5 2M9.5 2.5h5"),
    ("menu", 24.0, "M4 4h6.5v6.5H4zM13.5 4H20v6.5h-6.5zM4 13.5h6.5V20H4zM13.5 13.5H20V20h-6.5z"),
    ("cool", 24.0, "M12 2.5v19M3.8 7.2l16.4 9.6M20.2 7.2L3.8 16.8"),
    ("radar", 24.0, "O12 12 9O12 12 3.5M12 12l6.4-6.4"),
    ("air", 24.0, "M3 9h11.5a3 3 0 1 0-3-3M3 14.5h15a3 3 0 1 1-3 3"),
    ("grav", 24.0, "M12 3v12M7 10l5 5 5-5M4 20.5h16"),
    (
        "emit",
        24.0,
        "O12 12 2M7.8 16.2a6 6 0 0 1 0-8.4M16.2 7.8a6 6 0 0 1 0 8.4M4.9 19a10 10 0 0 1 0-14M19.1 5a10 10 0 0 1 0 14",
    ),
    ("h2", 24.0, "M12 2.8l8 4.6v9.2l-8 4.6-8-4.6V7.4zM9.5 8.7v6.6M14.5 8.7v6.6M9.5 12h5"),
    ("water", 24.0, "M12 3s6.5 7 6.5 11.5a6.5 6.5 0 0 1-13 0C5.5 10 12 3 12 3z"),
    ("food", 24.0, "M6 3v5.5a3 3 0 0 0 6 0V3M9 3v18M17.5 3c-2.5 2-3 6.5-1.5 10h1.5v8"),
    ("heart", 24.0, "M12 20.5S3.5 15 3.5 9a4.5 4.5 0 0 1 8.5-2 4.5 4.5 0 0 1 8.5 2c0 6-8.5 11.5-8.5 11.5z"),
    ("temp", 24.0, "M14.5 13.5V5.5a2.5 2.5 0 0 0-5 0v8a4.5 4.5 0 1 0 5 0z"),
    ("pin", 24.0, "M12 21.5S5 14.5 5 9.5a7 7 0 0 1 14 0c0 5-7 12-7 12zO12 9.5 2.5"),
    ("task", 24.0, "M6 4.5h12v17H6zM9.5 2.5h5v4h-5zM9 11h6M9 15.5h6"),
    ("star", 24.0, "M12 3l2.7 6 6.3.7-4.7 4.3 1.3 6.5L12 17.3 6.4 20.5l1.3-6.5L3 9.7 9.3 9z"),
    ("missile", 24.0, "M4 20l1.5-5L15 5.5C17 3.5 20 3.5 20.5 3.5S20.5 7 18.5 9L9 18.5zM9 11l-4.5.5M13 15l-.5 4.5"),
    ("warn", 24.0, "M12 3.5L22 20.5H2zM12 10v5M12 17.5v.5"),
    ("info", 24.0, "O12 12 9M12 11v5.5M12 7.5v.3"),
    ("hull", 24.0, "M12 2.5l2 7 7.5 6.5v2L14 16.5l-.5 4.5h-3L10 16.5 2.5 18v-2L10 9.5z"),
    ("boost", 24.0, "M5 13l7-7 7 7M5 19.5l7-7 7 7"),
    ("foot", 24.0, "M10 21l2-6-3-3 1-5 3 1 3 3M9 12l-3 0M12 15l3 6O13.5 4 2"),
    ("ship", 128.0, "M0-62L9-24 17-8 58 24 58 37 17 30 13 48 0 42-13 48-17 30-58 37-58 24-17-8-9-24Z"),
    ("ship_front", 208.0, "M-22 0L-11-17 11-17 22 0 100 7 100 13 22 14 11 21-11 21-22 14-100 13-100 7Z"),
];

type Pt = (f64, f64);

fn shape(name: &str) -> Option<&'static (&'static str, f64, &'static str)> {
    SHAPES.iter().find(|s| s.0 == name)
}

/// Reads the numbers of an SVG path, which can follow each other without a space: "l2.7.7-4".
struct Numbers<'a> {
    text: &'a [u8],
    at: usize,
}

impl Numbers<'_> {
    fn skip(&mut self) {
        while self.at < self.text.len() && (self.text[self.at] == b' ' || self.text[self.at] == b',') {
            self.at += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.text.get(self.at)?;
        if c.is_ascii_alphabetic() {
            self.at += 1;
            return Some(c);
        }
        None
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.at >= self.text.len()
    }

    fn next(&mut self) -> f64 {
        self.skip();
        let from = self.at;
        let mut dot = false;
        while let Some(c) = self.text.get(self.at) {
            match c {
                b'-' if self.at == from => {}
                b'.' if !dot => dot = true,
                b'0'..=b'9' => {}
                _ => break,
            }
            self.at += 1;
        }
        std::str::from_utf8(&self.text[from..self.at]).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
}

/// An arc of an ellipse with one radius, from a to b, as SVG describes it.
fn arc_points(a: Pt, b: Pt, r: f64, large: bool, sweep: bool, out: &mut Vec<Pt>) {
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let half2 = dx * dx + dy * dy;
    let r = r.max(half2.sqrt());
    let k = ((r * r - half2).max(0.0) / half2.max(1e-9)).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let c = ((a.0 + b.0) / 2.0 + k * dy, (a.1 + b.1) / 2.0 - k * dx);
    let from = (a.1 - c.1).atan2(a.0 - c.0);
    let mut turn = (b.1 - c.1).atan2(b.0 - c.0) - from;
    if sweep && turn < 0.0 {
        turn += std::f64::consts::TAU;
    } else if !sweep && turn > 0.0 {
        turn -= std::f64::consts::TAU;
    }
    let steps = (turn.abs() / 0.18).ceil().max(1.0) as usize;
    out.extend((1..=steps).map(|i| {
        let t = from + turn * i as f64 / steps as f64;
        (c.0 + r * t.cos(), c.1 + r * t.sin())
    }));
}

/// An SVG path as lines: (points, closed) for each part of it.
fn outline(d: &str) -> Vec<(Vec<Pt>, bool)> {
    let mut n = Numbers { text: d.as_bytes(), at: 0 };
    let mut parts: Vec<(Vec<Pt>, bool)> = Vec::new();
    let (mut at, mut cmd, mut handle) = ((0.0, 0.0), b'M', None::<Pt>);
    while !n.done() {
        let given = n.command();
        if let Some(c) = given {
            cmd = c;
        }
        let rel = cmd.is_ascii_lowercase();
        let from = if rel { at } else { (0.0, 0.0) };
        let point = |n: &mut Numbers| {
            let x = n.next();
            (from.0 + x, from.1 + n.next())
        };
        let mut curve = None;
        match cmd.to_ascii_uppercase() {
            b'M' => {
                at = point(&mut n);
                parts.push((vec![at], false));
                cmd = if rel { b'l' } else { b'L' };
                handle = None;
                continue;
            }
            b'O' => {
                let c = point(&mut n);
                let r = n.next();
                let mut round = vec![(c.0 + r, c.1)];
                arc_points((c.0 + r, c.1), (c.0 - r, c.1), r, false, true, &mut round);
                arc_points((c.0 - r, c.1), (c.0 + r, c.1), r, false, true, &mut round);
                parts.push((round, true));
                continue;
            }
            b'Z' => {
                if let Some(p) = parts.last_mut() {
                    p.1 = true;
                    at = p.0[0];
                }
                handle = None;
                continue;
            }
            _ => {}
        }
        if parts.last().is_none_or(|p| p.1) {
            parts.push((vec![at], false));
        }
        let points = &mut parts.last_mut().expect("a part was just added").0;
        match cmd.to_ascii_uppercase() {
            b'L' => at = point(&mut n),
            b'H' => at.0 = from.0 + n.next(),
            b'V' => at.1 = from.1 + n.next(),
            b'C' => curve = Some((point(&mut n), point(&mut n), point(&mut n))),
            b'S' => {
                let first = handle.map(|h| (2.0 * at.0 - h.0, 2.0 * at.1 - h.1)).unwrap_or(at);
                curve = Some((first, point(&mut n), point(&mut n)));
            }
            b'A' => {
                let (r, _, _, large, sweep) = (n.next(), n.next(), n.next(), n.next(), n.next());
                let to = point(&mut n);
                arc_points(at, to, r, large != 0.0, sweep != 0.0, points);
                at = to;
                handle = None;
                continue;
            }
            _ => break,
        }
        handle = None;
        if let Some((a, b, to)) = curve {
            for i in 1..=10 {
                let (t, u) = (i as f64 / 10.0, 1.0 - i as f64 / 10.0);
                let mix = |p: f64, q: f64, r: f64, s: f64| {
                    u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s
                };
                points.push((mix(at.0, a.0, b.0, to.0), mix(at.1, a.1, b.1, to.1)));
            }
            (at, handle) = (to, Some(b));
        } else {
            points.push(at);
        }
    }
    parts
}

fn from_line(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// How much of a pixel something covers, from how far its edge is (positive = inside).
#[inline]
fn cover(inside: f64) -> u8 {
    ((inside + 0.5).clamp(0.0, 1.0) * 255.0) as u8
}

/// An icon `size` pixels wide, its lines `stroke` pixels wide with round ends, turned by `turn` quarter turns; or what's
/// inside its outline, with no stroke.
fn draw_shape(name: &str, size: f64, stroke: f64, turn: u8) -> Mask {
    let Some((_, wide, d)) = shape(name) else { return Mask { w: 1, h: 1, a: vec![0] } };
    let k = size / wide;
    let side = (size + stroke).ceil() as i32 + 2;
    let mid = side as f64 / 2.0;
    let centre = if *wide > 24.0 { 0.0 } else { wide / 2.0 };
    let place = |p: &Pt| {
        let (mut x, mut y) = ((p.0 - centre) * k, (p.1 - centre) * k);
        for _ in 0..turn {
            (x, y) = (-y, x);
        }
        (mid + x, mid + y)
    };
    let lines: Vec<(Pt, Pt)> = outline(d)
        .iter()
        .flat_map(|(points, closed)| {
            let p: Vec<Pt> = points.iter().map(place).collect();
            let mut l: Vec<(Pt, Pt)> = p.windows(2).map(|w| (w[0], w[1])).collect();
            if l.is_empty() || *closed {
                l.push((p[p.len() - 1], p[0]));
            }
            l
        })
        .collect();
    let mut a = vec![0u8; (side * side) as usize];
    for (i, v) in a.iter_mut().enumerate() {
        let p = ((i as i32 % side) as f64 + 0.5, (i as i32 / side) as f64 + 0.5);
        let near = lines.iter().map(|(a, b)| from_line(p, *a, *b)).fold(f64::MAX, f64::min);
        *v = if stroke > 0.0 {
            cover(stroke / 2.0 - near)
        } else {
            let crossed =
                |(a, b): &&(Pt, Pt)| (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1);
            let inside = lines.iter().filter(crossed).count() % 2 == 1;
            cover(if inside { near } else { -near })
        };
    }
    Mask { w: side, h: side, a }
}

/// A shape as the rows of pixels it covers, so what's around it and inside it costs nothing to draw.
struct Runs(Vec<Run>);

struct Run {
    x: i32,
    y: i32,
    long: i32,
    cover: u8,
}

impl Runs {
    /// Add a pixel. They come row by row, from left to right.
    fn put(&mut self, x: i32, y: i32, cover: u8) {
        if cover == 0 {
            return;
        }
        match self.0.last_mut() {
            Some(r) if r.cover == cover && r.y == y && r.x + r.long == x => r.long += 1,
            _ => self.0.push(Run { x, y, long: 1, cover }),
        }
    }

    fn draw(&self, s: &mut Surface, x: i32, y: i32, color: Rgb) {
        for r in &self.0 {
            if r.cover == 255 {
                s.fill(color, Rect::new(x + r.x, y + r.y, r.long, 1));
            } else {
                (0..r.long).for_each(|i| s.mix(x + r.x + i, y + r.y, color, r.cover));
            }
        }
    }
}

/// What's been drawn so far.
#[derive(Default)]
pub struct Shapes {
    /// (name, size and stroke in sixteenths of a pixel, quarter turns) -> the shape, and how wide it is
    icons: HashMap<(&'static str, i32, i32, u8), Rc<(Runs, i32)>>,
    /// where its middle is in its pixel, radius and width in sixteenths of a pixel, from and to in quarter degrees
    arcs: HashMap<[i32; 6], Rc<Runs>>,
    /// size -> line of text
    bold: HashMap<i32, HashMap<String, Rc<Mask>>>,
}

/// The same letters with thicker lines. (The font file has more weights, but fontdue only reads the first.)
fn thicken(m: &Mask, size_px: i32) -> Mask {
    let more = size_px as f64 * 0.028;
    let spread = |a: &[u8], w: i32, h: i32, dx: i32, dy: i32, by: f64| -> Vec<u8> {
        let (whole, part) = (by.floor() as i32, by.fract());
        let at = |x: i32, y: i32| if x >= 0 && y >= 0 { a[(y * w + x) as usize] } else { 0 };
        let mut out = vec![0; a.len()];
        for y in 0..h {
            for x in 0..w {
                let mut v = (at(x - dx * (whole + 1), y - dy * (whole + 1)) as f64 * part) as u8;
                for i in 0..=whole {
                    v = v.max(at(x - dx * i, y - dy * i));
                }
                out[(y * w + x) as usize] = v;
            }
        }
        out
    };
    let w = m.w + more.ceil() as i32;
    let mut wide = vec![0; (w * m.h) as usize];
    for y in 0..m.h {
        let (from, to) = ((y * m.w) as usize, (y * w) as usize);
        wide[to..to + m.w as usize].copy_from_slice(&m.a[from..from + m.w as usize]);
    }
    let a = spread(&wide, w, m.h, 1, 0, more);
    Mask { w, h: m.h, a: spread(&a, w, m.h, 0, 1, more * 0.45) }
}

impl Painter {
    fn shape_runs(&self, name: &str, size: f64, stroke: f64, turn: u8) -> Option<Rc<(Runs, i32)>> {
        let name = shape(name)?.0;
        let key = (name, rnd(size * 16.0), rnd(stroke * 16.0), turn);
        let kept = &mut self.shapes.borrow_mut().icons;
        if kept.len() > 400 {
            kept.clear();
        }
        let make = || {
            let m = draw_shape(name, size, stroke, turn);
            let mut runs = Runs(Vec::new());
            for (i, a) in m.a.iter().enumerate() {
                runs.put(i as i32 % m.w, i as i32 / m.w, *a);
            }
            Rc::new((runs, m.w))
        };
        Some(kept.entry(key).or_insert_with(make).clone())
    }

    /// Part of a ring, in degrees clockwise from the top. r is the middle of the band, w how wide it is.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&self, s: &mut Surface, at: Pt, r: f64, from: f64, to: f64, w: f64, color: Rgb) {
        let (x, y) = (at.0.floor(), at.1.floor());
        let fine = |v: f64| rnd(v * 16.0);
        let key = [fine(at.0 - x), fine(at.1 - y), fine(r), fine(w), rnd(from * 4.0), rnd(to * 4.0)];
        let kept = &mut self.shapes.borrow_mut().arcs;
        // a gauge that moves is a new arc each time
        if kept.len() > 150 {
            kept.clear();
        }
        let arc = kept.entry(key).or_insert_with(|| {
            // as the key has it, so it's the same picture whether it was kept or not
            let [cx, cy, r, w] = [key[0], key[1], key[2], key[3]].map(|v| v as f64 / 16.0);
            let mut runs = Runs(Vec::new());
            arc_pixels((cx, cy), r, key[4] as f64 / 4.0, key[5] as f64 / 4.0, w, &mut |x, y, a| runs.put(x, y, a));
            Rc::new(runs)
        });
        arc.draw(s, x as i32, y as i32, color);
    }

    fn bold(&self, text: &str, size_px: i32) -> Rc<Mask> {
        if let Some(m) = self.shapes.borrow().bold.get(&size_px).and_then(|l| l.get(text)) {
            return m.clone();
        }
        let m = Rc::new(thicken(&self.mask(text, size_px), size_px));
        let kept = &mut self.shapes.borrow_mut().bold;
        // a speed or a countdown is a new line of text each time
        if kept.values().map(|l| l.len()).sum::<usize>() > 300 {
            kept.clear();
        }
        kept.entry(size_px).or_default().insert(text.to_string(), m.clone());
        m
    }

    /// How wide words() makes a line of text, in pixels.
    pub fn words_width(&self, text: &str, size: f64, bold: bool) -> f64 {
        let px = self.px(size);
        self.width(text, px) as f64 + if bold { (px as f64 * 0.028).ceil() } else { 0.0 }
    }

    /// One line of text, its capitals centred on y. side is where x is: 'l', 'c' or 'r'.
    #[allow(clippy::too_many_arguments)]
    pub fn words(&self, s: &mut Surface, text: &str, at: Pt, size: f64, color: Rgb, side: char, bold: bool) -> f64 {
        let px = self.px(size);
        let m = if bold { self.bold(text, px) } else { self.mask(text, px) };
        let left = match side {
            'l' => at.0,
            'r' => at.0 - m.w as f64,
            _ => at.0 - m.w as f64 / 2.0,
        };
        m.draw(s, rnd(left), rnd(at.1) - m.h / 2 - self.cap_shift(px), color);
        m.w as f64
    }

    /// An icon around its middle, in pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn icon(&self, s: &mut Surface, name: &str, at: Pt, size: f64, stroke: f64, color: Rgb, turn: u8) {
        if let Some(m) = self.shape_runs(name, size, stroke, turn) {
            let half = m.1 as f64 / 2.0;
            m.0.draw(s, rnd(at.0 - half), rnd(at.1 - half), color);
        }
    }
}

/// The pixels of part of a ring, and how much of each it covers, row by row.
fn arc_pixels(at: Pt, r: f64, from: f64, to: f64, w: f64, put: &mut dyn FnMut(i32, i32, u8)) {
    let span = to - from;
    if span <= 0.0 {
        return;
    }
    let whole = span >= 360.0;
    let (outer, inner) = (r + w / 2.0, (r - w / 2.0).max(0.0));
    let (a, b) = (from.to_radians(), to.to_radians());
    // the two ends, as the direction a pixel is on the ring's side of
    let (start, end) = ((a.cos(), a.sin()), (-b.cos(), -b.sin()));
    let wide = span > 180.0;
    let (y0, y1) = ((at.1 - outer - 1.0).floor() as i32, (at.1 + outer + 1.0).ceil() as i32);
    for y in y0..=y1 {
        let dy = y as f64 + 0.5 - at.1;
        let reach = (outer + 1.0).powi(2) - dy * dy;
        if reach <= 0.0 {
            continue;
        }
        let reach = reach.sqrt();
        let hole = ((inner - 1.0).max(0.0).powi(2) - dy * dy).max(0.0).sqrt();
        let mut run = |x0: i32, x1: i32| {
            for x in x0..=x1 {
                let dx = x as f64 + 0.5 - at.0;
                let far = (dx * dx + dy * dy).sqrt();
                let mut inside = (outer - far).min(far - inner);
                if inside <= -0.5 {
                    continue;
                }
                if !whole {
                    let (p, q) = (dx * start.0 + dy * start.1, dx * end.0 + dy * end.1);
                    inside = inside.min(if wide { p.max(q) } else { p.min(q) });
                }
                put(x, y, cover(inside));
            }
        };
        let (left, right) = ((at.0 - reach).floor() as i32, (at.0 + reach).ceil() as i32);
        if hole > 1.0 {
            run(left, (at.0 - hole).ceil() as i32);
            run(((at.0 + hole).floor() as i32).max((at.0 - hole).ceil() as i32 + 1), right);
        } else {
            run(left, right);
        }
    }
}

/// A filled circle.
pub fn dot(s: &mut Surface, at: Pt, r: f64, color: Rgb) {
    let reach = r.ceil() as i32 + 1;
    let (cx, cy) = (rnd(at.0), rnd(at.1));
    for y in cy - reach..=cy + reach {
        for x in cx - reach..=cx + reach {
            let far = ((x as f64 + 0.5 - at.0).powi(2) + (y as f64 + 0.5 - at.1).powi(2)).sqrt();
            s.mix(x, y, color, cover(r - far));
        }
    }
}

/// A line with round ends.
pub fn line(s: &mut Surface, a: Pt, b: Pt, w: f64, color: Rgb) {
    let edge = w / 2.0 + 1.0;
    let (x0, x1) = ((a.0.min(b.0) - edge).floor() as i32, (a.0.max(b.0) + edge).ceil() as i32);
    let (y0, y1) = ((a.1.min(b.1) - edge).floor() as i32, (a.1.max(b.1) + edge).ceil() as i32);
    for y in y0..=y1 {
        for x in x0..=x1 {
            s.mix(x, y, color, cover(w / 2.0 - from_line((x as f64 + 0.5, y as f64 + 0.5), a, b)));
        }
    }
}

/// How the edge of a tile is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Solid,
    /// dashes and gaps of these lengths
    Dashed(i32, i32),
}

/// A tile with round corners: filled, or an edge w pixels wide.
pub fn tile(s: &mut Surface, r: Rect, radius: f64, w: f64, color: Rgb, edge: Edge) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let radius = radius.min(r.w as f64 / 2.0).min(r.h as f64 / 2.0);
    let c = radius.ceil() as i32;
    let thick = rnd(w).max(1);
    if w <= 0.0 {
        s.fill(color, Rect::new(r.x + c, r.y, r.w - 2 * c, r.h));
        s.fill(color, Rect::new(r.x, r.y + c, c, r.h - 2 * c));
        s.fill(color, Rect::new(r.right() - c, r.y + c, c, r.h - 2 * c));
    } else {
        let (on, off) = match edge {
            Edge::Solid => (i32::MAX / 4, 0),
            Edge::Dashed(on, off) => (on.max(1), off.max(1)),
        };
        let mut at = 0;
        while at < r.w - 2 * c {
            let long = on.min(r.w - 2 * c - at);
            s.fill(color, Rect::new(r.x + c + at, r.y, long, thick));
            s.fill(color, Rect::new(r.x + c + at, r.bottom() - thick, long, thick));
            at += on + off;
        }
        at = 0;
        while at < r.h - 2 * c {
            let long = on.min(r.h - 2 * c - at);
            s.fill(color, Rect::new(r.x, r.y + c + at, thick, long));
            s.fill(color, Rect::new(r.right() - thick, r.y + c + at, thick, long));
            at += on + off;
        }
    }
    for y in 0..c {
        for x in 0..c {
            let far = ((radius - x as f64 - 0.5).powi(2) + (radius - y as f64 - 0.5).powi(2)).sqrt();
            let inside = if w > 0.0 { (radius - far).min(far - (radius - thick as f64)) } else { radius - far };
            let a = cover(inside);
            for (px, py) in [
                (r.x + x, r.y + y),
                (r.right() - 1 - x, r.y + y),
                (r.x + x, r.bottom() - 1 - y),
                (r.right() - 1 - x, r.bottom() - 1 - y),
            ] {
                s.mix(px, py, color, a);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_can_be_read_and_stays_in_its_square() {
        for (name, wide, d) in SHAPES {
            let parts = outline(d);
            assert!(!parts.is_empty(), "{name}");
            let half = if *wide > 24.0 { wide / 2.0 } else { 0.0 };
            for (x, y) in parts.iter().flat_map(|p| &p.0) {
                assert!((-0.6..=wide + 0.6).contains(&(x + half)), "{name}: x {x}");
                assert!((-0.6..=wide + 0.6).contains(&(y + half)), "{name}: y {y}");
            }
            let m = draw_shape(name, 40.0, 2.0, 0);
            assert!(m.a.iter().filter(|a| **a > 200).count() > 20, "{name} is empty");
        }
    }

    #[test]
    fn numbers_without_spaces() {
        assert_eq!(outline("M1 2l2.7.7-4")[0].0[1], (3.7, 2.7));
        let round = &outline("O12 12 9")[0];
        assert!(round.1 && round.0.iter().all(|p| ((p.0 - 12.0).hypot(p.1 - 12.0) - 9.0).abs() < 1e-6));
    }

    #[test]
    fn an_arc_covers_its_part_of_the_ring() {
        let painter = Painter::new(&serde_json::json!({}), 1.0);
        let lit = |from: f64, to: f64| {
            let mut s = Surface::new(100, 100);
            painter.arc(&mut s, (50.0, 50.0), 40.0, from, to, 6.0, (255, 255, 255));
            s.px.iter().map(|p| (p & 255) as f64 / 255.0).sum::<f64>()
        };
        let ring = std::f64::consts::TAU * 40.0 * 6.0;
        for (from, to) in [(0.0, 360.0), (0.0, 90.0), (-38.0, 38.0), (225.0, 495.0), (100.0, 280.0)] {
            let want = ring * (to - from) / 360.0;
            assert!((lit(from, to) - want).abs() < want * 0.04, "{from} to {to}: {} not {want}", lit(from, to));
        }
    }
}
