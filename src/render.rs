//! Drawing helpers: text, shapes, OSB geometry and the phosphor glow.
use crate::canvas::{Blend, Rect, Rgb, Surface};
use crate::util::pyround;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

pub const BASE: f64 = 768.0; // layout reference size; everything scales from a 768 px square
pub const SYMBOL_PX: f64 = 24.0; // width of the arrows drawn for + and - button labels
pub const EDGE_LINE_PX: f64 = 12.0; // from the screen edge to the group lines, with the side buttons' marks on them
pub const MARK_PX: f64 = 18.0;
pub const BLACK_MARK_PX: f64 = 12.0;

/// Text flags for Painter::text.
pub const BOX: u8 = 1;
pub const INVERSE: u8 = 2;
pub const FILL: u8 = 4;
pub const DOUBLE: u8 = 8;
/// A lit button: a dark tile in the accent color, with a thin edge.
pub const TINT: u8 = 16;

pub type Pt = (f64, f64);

#[inline]
pub fn rnd(v: f64) -> i32 {
    pyround(v) as i32
}

/// A color: one of the theme's names ("fg", "dim", "warn", a button's own color ...) or an exact one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Col<'a> {
    N(&'a str),
    C(Rgb),
}

impl<'a> From<&'a str> for Col<'a> {
    fn from(s: &'a str) -> Self {
        Col::N(s)
    }
}
impl<'a> From<&'a String> for Col<'a> {
    fn from(s: &'a String) -> Self {
        Col::N(s.as_str())
    }
}
impl From<Rgb> for Col<'_> {
    fn from(c: Rgb) -> Self {
        Col::C(c)
    }
}

// ---- the font ----

/// Bahnschrift is the DIN lettering of road signs and instruments: narrow, so more of it fits, and easy to read small.
const FONT_FILES: [&str; 5] = ["bahnschrift.ttf", "consolab.ttf", "lucon.ttf", "courbd.ttf", "consola.ttf"];
const MONO_FILES: [&str; 4] = ["consolab.ttf", "lucon.ttf", "courbd.ttf", "consola.ttf"];

/// The MFD pages' font.
pub fn font() -> &'static fontdue::Font {
    static F: OnceLock<fontdue::Font> = OnceLock::new();
    F.get_or_init(|| installed(&FONT_FILES))
}

/// The font for screens made of same-sized cells, like the MCDU's (Consolas, then Lucida Console, then Courier New).
pub fn mono_font() -> &'static fontdue::Font {
    static F: OnceLock<fontdue::Font> = OnceLock::new();
    F.get_or_init(|| installed(&MONO_FILES))
}

/// The first of these that Windows has.
fn installed(files: &[&str]) -> fontdue::Font {
    let dir =
        std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into()).join("Fonts");
    for name in files {
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            if let Ok(f) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings { scale: 64.0, ..Default::default() })
            {
                return f;
            }
        }
    }
    panic!("no usable font found in {}", dir.display());
}

#[derive(Clone, Copy)]
pub struct LineMetrics {
    pub ascent: i32,
    pub height: i32,
    pub linesize: i32,
}

pub fn metrics(size_px: i32) -> LineMetrics {
    let m = font().horizontal_line_metrics(size_px as f32).unwrap_or(fontdue::LineMetrics {
        ascent: size_px as f32 * 0.8,
        descent: -(size_px as f32) * 0.2,
        line_gap: 0.0,
        new_line_size: size_px as f32,
    });
    let ascent = m.ascent.ceil() as i32;
    let descent = (-m.descent).ceil() as i32;
    LineMetrics { ascent, height: ascent + descent, linesize: (m.new_line_size.ceil() as i32).max(ascent + descent) }
}

/// One line of text as coverage (0-255).
pub struct Mask {
    pub w: i32,
    pub h: i32,
    pub a: Vec<u8>,
}

impl Mask {
    /// The rectangle around the pixels that have anything in them.
    pub fn bounding(&self) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (self.w, self.h, -1, -1);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.a[(y * self.w + x) as usize] != 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 < 0 {
            Rect::new(0, 0, 0, 0)
        } else {
            Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
        }
    }

    pub fn draw(&self, surf: &mut Surface, x: i32, y: i32, c: Rgb) {
        for row in 0..self.h {
            for col in 0..self.w {
                let a = self.a[(row * self.w + col) as usize];
                if a != 0 {
                    surf.mix(x + col, y + row, c, a);
                }
            }
        }
    }
}

type Glyph = (fontdue::Metrics, Vec<u8>);

#[derive(Default)]
struct Caches {
    glyphs: HashMap<(char, i32), Rc<Glyph>>,
    texts: HashMap<(String, i32), Rc<Mask>>,
    widths: HashMap<(String, i32), i32>,
    cap_shifts: HashMap<i32, i32>,
}

impl Caches {
    fn glyph(&mut self, ch: char, size: i32) -> Rc<Glyph> {
        if self.glyphs.len() > 4000 {
            self.glyphs.clear();
        }
        self.glyphs.entry((ch, size)).or_insert_with(|| Rc::new(font().rasterize(ch, size as f32))).clone()
    }

    fn width(&mut self, line: &str, size: i32) -> i32 {
        if let Some(w) = self.widths.get(&(line.to_string(), size)) {
            return *w;
        }
        let mut pen = 0;
        for ch in line.chars() {
            pen += self.glyph(ch, size).0.advance_width.round() as i32;
        }
        if self.widths.len() > 2000 {
            self.widths.clear();
        }
        self.widths.insert((line.to_string(), size), pen);
        pen
    }

    fn mask(&mut self, line: &str, size: i32) -> Rc<Mask> {
        if let Some(m) = self.texts.get(&(line.to_string(), size)) {
            return m.clone();
        }
        let lm = metrics(size);
        let mut placed = Vec::new();
        let mut pen = 0;
        let mut right = 0;
        for ch in line.chars() {
            let g = self.glyph(ch, size);
            right = right.max(pen + g.0.xmin + g.0.width as i32);
            placed.push((pen, g.clone()));
            pen += g.0.advance_width.round() as i32;
        }
        let w = pen.max(right).max(1);
        let h = lm.height.max(1);
        let mut a = vec![0u8; (w * h) as usize];
        for (x0, g) in placed {
            let (m, bmp) = &*g;
            let top = lm.ascent - (m.ymin + m.height as i32);
            for gy in 0..m.height as i32 {
                let y = top + gy;
                if y < 0 || y >= h {
                    continue;
                }
                for gx in 0..m.width as i32 {
                    let x = x0 + m.xmin + gx;
                    if x < 0 || x >= w {
                        continue;
                    }
                    let v = bmp[(gy * m.width as i32 + gx) as usize];
                    let i = (y * w + x) as usize;
                    a[i] = a[i].max(v);
                }
            }
        }
        let m = Rc::new(Mask { w, h, a });
        if self.texts.len() > 800 {
            self.texts.clear();
        }
        self.texts.insert((line.to_string(), size), m.clone());
        m
    }
}

pub struct Painter {
    pub colors: HashMap<String, Rgb>,
    pub scale: std::cell::Cell<f64>,
    caches: RefCell<Caches>,
    /// the icons and the bolder words of ink.rs
    pub shapes: RefCell<crate::ink::Shapes>,
}

pub fn rgb_of(v: &serde_json::Value) -> Option<Rgb> {
    let a = v.as_array()?;
    if a.len() < 3 {
        return None;
    }
    let c = |i: usize| a[i].as_f64().map(|x| x.clamp(0.0, 255.0) as u8);
    Some((c(0)?, c(1)?, c(2)?))
}

impl Painter {
    pub fn new(colors: &serde_json::Value, scale: f64) -> Painter {
        let mut map = HashMap::new();
        if let Some(o) = colors.as_object() {
            for (k, v) in o {
                if let Some(c) = rgb_of(v) {
                    map.insert(k.clone(), c);
                }
            }
        }
        map.entry("fg".into()).or_insert((60, 255, 90));
        map.entry("dim".into()).or_insert((25, 110, 40));
        Painter {
            colors: map,
            scale: std::cell::Cell::new(scale),
            caches: RefCell::new(Caches::default()),
            shapes: Default::default(),
        }
    }

    pub fn color<'a>(&self, c: impl Into<Col<'a>>) -> Rgb {
        match c.into() {
            Col::C(c) => c,
            Col::N(n) => self.colors.get(n).copied().unwrap_or(self.colors["fg"]),
        }
    }

    /// The dimmer version of a color. Buttons with their own color have their own.
    pub fn dim_of<'a>(&self, c: impl Into<Col<'a>>) -> Rgb {
        let c = c.into();
        if c == Col::N("fg") {
            return self.colors["dim"];
        }
        if let Col::N(n) = c {
            if let Some(own) = self.colors.get(&format!("{n}:dim")) {
                return *own;
            }
        }
        let (r, g, b) = self.color(c);
        ((r as f64 * 0.55) as u8, (g as f64 * 0.55) as u8, (b as f64 * 0.55) as u8)
    }

    /// True for a button's usual color: green, or its own color.
    pub fn is_normal<'a>(&self, c: impl Into<Col<'a>>) -> bool {
        match c.into() {
            Col::N("fg") => true,
            Col::N(n) => self.colors.contains_key(&format!("{n}:dim")),
            Col::C(_) => false,
        }
    }

    pub fn px(&self, v: f64) -> i32 {
        (pyround(v * self.scale.get()) as i32).max(1)
    }

    pub fn mask(&self, line: &str, size_px: i32) -> Rc<Mask> {
        self.caches.borrow_mut().mask(line, size_px)
    }

    pub fn linesize(&self, size_px: i32) -> i32 {
        metrics(size_px).linesize
    }

    /// Draw (multi-line) text. anchor is a pygame.Rect attribute name. Flags: BOX outlines it (Hornet "selected"),
    /// INVERSE is a filled block, FILL a black background behind it, DOUBLE the game's double border (with BOX or
    /// INVERSE; for cautions only, so they never look like a lit button), TINT a dark tile with a thin edge (lit). Boxes have cut corners. Returns the outer
    /// rectangle.
    pub fn text<'a>(
        &self,
        surf: &mut Surface,
        s: &str,
        pos: Pt,
        size: f64,
        color: impl Into<Col<'a>>,
        anchor: &str,
        flags: u8,
    ) -> Rect {
        let color = color.into();
        let col = self.color(color);
        let size_px = self.px(size);
        let (boxed, inverse, fill, double) =
            (flags & BOX != 0, flags & INVERSE != 0, flags & FILL != 0, flags & DOUBLE != 0);
        let ink = if inverse { (0, 0, 0) } else { col };
        let tint = flags & TINT != 0;
        let masks: Vec<Rc<Mask>> = s.split('\n').map(|l| self.mask(l, size_px)).collect();
        let lh = rnd(self.linesize(size_px) as f64 * 0.92);
        let w = masks.iter().map(|m| m.w).max().unwrap_or(1);
        let h = lh * (masks.len() as i32 - 1) + masks.last().map(|m| m.h).unwrap_or(0);
        let rect = Rect::new(0, 0, w, h).anchored(anchor, (rnd(pos.0), rnd(pos.1)));
        let pad = self.px(4.0);
        let mut outer = if double {
            rect.inflate(pad * 6, pad * 3)
        } else if boxed || inverse || tint {
            rect.inflate(pad * 3, pad)
        } else {
            rect.inflate(pad * 2, pad)
        };
        if boxed || inverse || tint {
            outer.move_ip(0, self.cap_shift(size_px));
        }
        if inverse {
            self.tile(surf, outer, col, 0, 5.0);
        } else if tint {
            let edge = if color == Col::N("fg") { self.color("accent") } else { col };
            self.tile(surf, outer, crate::styles::shade(edge, 0.26), 0, 5.0);
            self.tile(surf, outer, edge, 2, 5.0);
        } else if fill {
            surf.fill((0, 0, 0), outer.inflate(pad * 2, pad * 2));
        }
        for (k, m) in masks.iter().enumerate() {
            let top = rect.y + k as i32 * lh;
            let left = if anchor.contains("left") {
                rect.x
            } else if anchor.contains("right") {
                rect.right() - m.w
            } else {
                rect.centerx() - m.w / 2
            };
            m.draw(surf, left, top, ink);
        }
        if boxed {
            self.tile(surf, outer, col, 2, 5.0);
        }
        if double {
            self.tile(surf, outer.inflate(-pad * 2, -pad * 2), ink, 2, 3.0);
        }
        outer
    }

    /// Button label "+" or "-". By default, a hollow arrow: up for more, down for less. styles.rs has the others.
    pub fn symbol<'a>(
        &self,
        surf: &mut Surface,
        ch: &str,
        pos: Pt,
        color: impl Into<Col<'a>>,
        anchor: &str,
        inverse: bool,
        style: &str,
    ) -> Rect {
        let color = color.into();
        let mut r = Rect::new(0, 0, self.px(SYMBOL_PX), self.px(20.0)).anchored(anchor, (rnd(pos.0), rnd(pos.1)));
        if style != "hollow_arrows" {
            let extra = self.px(crate::styles::symbol_height(style)) - self.px(20.0);
            let dy = if anchor.contains("top") {
                extra / 2
            } else if anchor.contains("bottom") {
                -(extra / 2)
            } else {
                0
            };
            r.move_ip(0, dy);
            crate::styles::draw_symbol(self, surf, ch, r, color, inverse, style);
            return r.inflate(self.px(14.0), extra + self.px(8.0));
        }
        let outer = r.inflate(self.px(12.0), self.px(8.0));
        if inverse {
            self.tile(surf, outer, color, 0, 5.0);
        }
        let ink = if inverse { (0, 0, 0) } else { self.color(color) };
        let d = if ch == "+" { -1.0 } else { 1.0 };
        let half = (self.px(SYMBOL_PX) / 2) as f64;
        let (cx, cy) = (r.centerx() as f64, r.centery() as f64);
        let n = self.px(9.0) as f64;
        surf.draw_polygon(ink, &[(cx, cy + d * n), (cx - half, cy - d * n), (cx + half, cy - d * n)], self.px(3.0));
        outer
    }

    /// Pixels from the middle of a line to the middle of its capitals (negative = up). The text is all capitals and
    /// digits, so boxes centre on those, not on the room left for letter tails.
    pub fn cap_shift(&self, size_px: i32) -> i32 {
        if let Some(v) = self.caches.borrow().cap_shifts.get(&size_px) {
            return *v;
        }
        let m = self.mask("H", size_px);
        let v = m.bounding().centery() - m.h / 2;
        self.caches.borrow_mut().cap_shifts.insert(size_px, v);
        v
    }

    /// Rectangle with its corners cut off, like the game's MFD tiles. w = 0 fills it.
    pub fn tile<'a>(&self, surf: &mut Surface, r: Rect, color: impl Into<Col<'a>>, w: i32, cut: f64) {
        let c = self.px(cut) as f64;
        let (x0, y0, x1, y1) = (r.x as f64, r.y as f64, (r.right() - 1) as f64, (r.bottom() - 1) as f64);
        let pts = [
            (x0 + c, y0),
            (x1 - c, y0),
            (x1, y0 + c),
            (x1, y1 - c),
            (x1 - c, y1),
            (x0 + c, y1),
            (x0, y1 - c),
            (x0, y0 + c),
        ];
        let col = self.color(color);
        surf.draw_polygon(col, &pts, if w != 0 { self.px(w as f64) } else { 0 });
    }

    /// The faint color of scales, empty tracks and dividers.
    pub fn faint(&self) -> Rgb {
        crate::styles::shade(self.colors["dim"], 0.62)
    }

    /// Divider: a hairline with a short bright end on each side.
    pub fn rule(&self, surf: &mut Surface, a: Pt, b: Pt) {
        let (x0, x1, y, h, end) = (rnd(a.0), rnd(b.0), rnd(a.1), self.px(1.0), self.px(12.0));
        surf.fill(self.faint(), Rect::new(x0, y, x1 - x0, h));
        let accent = self.color("accent");
        surf.fill(accent, Rect::new(x0, y, end, self.px(2.0)));
        surf.fill(accent, Rect::new(x1 - end, y, end, self.px(2.0)));
    }

    /// Horizontal dotted divider.
    pub fn dotted<'a>(&self, surf: &mut Surface, a: Pt, b: Pt, color: impl Into<Col<'a>>) {
        let dot = self.px(3.0);
        let col = self.color(color);
        let step = self.px(9.0) as usize;
        for x in (rnd(a.0)..rnd(b.0) - dot + 1).step_by(step.max(1)) {
            surf.fill(col, Rect::new(x, rnd(a.1) - dot / 2, dot, dot));
        }
    }

    /// The width of one line of text, in pixels.
    pub fn width(&self, line: &str, size_px: i32) -> i32 {
        self.caches.borrow_mut().width(line, size_px)
    }

    /// (width, height) in pixels that text() would use for s, without padding.
    pub fn measure(&self, s: &str, size: f64) -> (i32, i32) {
        let size_px = self.px(size);
        let lines: Vec<&str> = s.split('\n').collect();
        let lh = rnd(self.linesize(size_px) as f64 * 0.92);
        let drawn = self.mask("H", size_px).h;
        let w = lines.iter().map(|l| self.width(l, size_px)).max().unwrap_or(0);
        (w, lh * (lines.len() as i32 - 1) + drawn)
    }

    /// The same for a button label, where "+" and "-" can be symbols. look: the symbols' style.
    pub fn label_size(&self, text: &str, size: f64, look: &str) -> (i32, i32) {
        if text != "+" && text != "-" {
            return self.measure(if text.is_empty() { " " } else { text }, size);
        }
        let (w, h) = match look {
            "words" => return self.measure(if text == "+" { "INC" } else { "DEC" }, size),
            "boxed" => (38.0, 30.0),
            "circled" => (34.0, 34.0),
            "soft_keys" => (38.0, 32.0),
            "bent_arrows" => (24.0, 42.0),
            _ => (24.0, 20.0),
        };
        (self.px(w), self.px(h))
    }

    pub fn line<'a>(&self, surf: &mut Surface, a: Pt, b: Pt, color: impl Into<Col<'a>>, w: f64) {
        surf.draw_line(self.color(color), a, b, self.px(w));
    }

    pub fn lines<'a>(&self, surf: &mut Surface, pts: &[Pt], color: impl Into<Col<'a>>, w: f64, closed: bool) {
        surf.draw_lines(self.color(color), closed, pts, self.px(w));
    }

    pub fn circle<'a>(&self, surf: &mut Surface, c: Pt, r: f64, color: impl Into<Col<'a>>, w: f64) {
        surf.draw_circle(self.color(color), c, r, if w != 0.0 { self.px(w) } else { 0 });
    }

    pub fn rect<'a>(&self, surf: &mut Surface, r: Rect, color: impl Into<Col<'a>>, w: f64) {
        surf.draw_rect(self.color(color), r, if w != 0.0 { self.px(w) } else { 0 });
    }

    pub fn arrow<'a>(&self, surf: &mut Surface, tail: Pt, tip: Pt, head: f64, color: impl Into<Col<'a>>, w: f64) {
        let col = self.color(color);
        self.line(surf, tail, tip, col, w);
        let ang = (tip.1 - tail.1).atan2(tip.0 - tail.0);
        for da in [2.6, -2.6] {
            self.line(surf, tip, (tip.0 + head * (ang + da).cos(), tip.1 + head * (ang + da).sin()), col, w);
        }
    }
}

// ---- OSB geometry -------------------------------------------------------------
// Hornet DDI numbering: 1-5 left (top->bottom), 6-10 top (left->right), 11-15 right (top->bottom), 16-20 bottom
// (right->left). MENU is 18.
//
// lay = (row, col): row = [x of the leftmost, x of the rightmost] button of the top and bottom rows; col = [y of the
// top, y of the bottom] button of the side columns. Both are fractions of the square; the buttons in between are evenly
// spaced.

pub type Lay = ([f64; 2], [f64; 2]);

fn pos(k: f64, ends: [f64; 2], s: f64) -> f64 {
    s * (ends[0] + (ends[1] - ends[0]) * k / 4.0)
}

pub fn osb_side(n: u32) -> char {
    ['L', 'T', 'R', 'B'][((n.max(1) - 1) / 5).min(3) as usize]
}

/// k = position along the side in button pitches (0-4), in numbering order.
fn edge_point_of(side: char, k: f64, s: f64, lay: &Lay) -> (f64, f64, char) {
    let (row, col) = (lay.0, lay.1);
    match side {
        'L' => (0.0, pos(k, col, s), side),
        'T' => (pos(k, row, s), 0.0, side),
        'R' => (s, pos(k, col, s), side),
        _ => (pos(4.0 - k, row, s), s, side),
    }
}

/// Point on the screen edge level with OSB n's centre, plus its side.
pub fn osb_edge_point(n: u32, s: f64, lay: &Lay) -> (f64, f64, char) {
    edge_point_of(osb_side(n), ((n.max(1) - 1) % 5) as f64, s, lay)
}

// Inner buttons sit in the gaps between green buttons, 4 per side, numbered like the OSBs: 1-4 left (top->bottom), 5-8
// top (left->right), 9-12 right (top->bottom), 13-16 bottom (right->left). Inner 5 is between OSB 6 and 7, and so on.
pub fn inner_edge_point(i: u32, s: f64, lay: &Lay) -> (f64, f64, char) {
    let i = i.max(1);
    edge_point_of(['L', 'T', 'R', 'B'][((i - 1) / 4).min(3) as usize], ((i - 1) % 4) as f64 + 0.5, s, lay)
}

fn anchor_of(p: (f64, f64, char), inset: f64) -> (f64, f64, &'static str) {
    let (x, y, side) = p;
    match side {
        'L' => (x + inset, y, "midleft"),
        'T' => (x, y + inset, "midtop"),
        'R' => (x - inset, y, "midright"),
        _ => (x, y - inset, "midbottom"),
    }
}

pub fn inner_anchor(i: u32, s: f64, lay: &Lay, inset: f64) -> (f64, f64, &'static str) {
    anchor_of(inner_edge_point(i, s, lay), inset)
}

/// (x, y, rect anchor) where OSB n's label goes.
pub fn osb_anchor(n: u32, s: f64, lay: &Lay, inset: f64) -> (f64, f64, &'static str) {
    anchor_of(osb_edge_point(n, s, lay), inset)
}

/// Inner buttons on the top and bottom rows are only half a pitch from their neighbours, too close for most words. If
/// inner button i's label (w wide) would touch an OSB's, it goes further in, past it: how far, and whether a line from
/// the button to the label stays clear of the others. osb: the size of an OSB's label, if it has one.
pub fn inner_lift(
    p: &Painter,
    i: u32,
    w: i32,
    s: f64,
    lay: &Lay,
    osb: impl Fn(u32) -> Option<(i32, i32)>,
) -> Option<(f64, bool)> {
    let (x, _, side) = inner_edge_point(i, s, lay);
    let first = match side {
        'T' => 6,
        'B' => 16,
        _ => return None,
    };
    let (mut past, mut clear) = (0, true);
    for n in first..first + 5 {
        let Some((ow, oh)) = osb(n) else { continue };
        let apart = (osb_edge_point(n, s, lay).0 - x).abs();
        if apart < (w + ow) as f64 / 2.0 + p.px(12.0) as f64 {
            past = past.max(oh);
            clear &= apart > ow as f64 / 2.0 + p.px(8.0) as f64;
        }
    }
    (past > 0).then(|| ((past + p.px(8.0)) as f64, clear))
}

/// Clickable zone for OSB n (window preview mouse clicks).
pub fn osb_hit(n: u32, s: f64, lay: &Lay) -> Rect {
    let (x, y, side) = osb_edge_point(n, s, lay);
    let ends = if side == 'T' || side == 'B' { lay.0 } else { lay.1 };
    let (depth, half) = (s * 0.17, s * (ends[1] - ends[0]) / 8.0);
    match side {
        'L' => Rect::f(0.0, y - half, depth, 2.0 * half),
        'T' => Rect::f(x - half, 0.0, 2.0 * half, depth),
        'R' => Rect::f(s - depth, y - half, depth, 2.0 * half),
        _ => Rect::f(x - half, s - depth, 2.0 * half, depth),
    }
}

/// How much of each blur the glow adds: a tight halo, and a wide one.
pub const GLOW_TIGHT: f64 = 0.20;
pub const GLOW_WIDE: f64 = 0.10;

/// Cheap phosphor bloom: blurred copies added back on top.
pub fn apply_glow(surf: &mut Surface, strength: f64) {
    if strength <= 0.0 {
        return;
    }
    let (w, h) = (surf.w, surf.h);
    // tight halo at 1/3 size plus a wide one at 1/10, combined at low resolution so only one full-size
    // downscale/upscale is needed per frame
    let mut tight = surf.smoothscale((w / 3).max(1), (h / 3).max(1));
    let wide = tight.smoothscale((w / 10).max(1), (h / 10).max(1));
    let mut wide = wide.smoothscale(tight.w, tight.h);
    for (layer, k) in [(&mut tight, GLOW_TIGHT), (&mut wide, GLOW_WIDE)] {
        let m = (255.0 * (k * strength).min(1.0)) as u8;
        layer.fill_blend((m, m, m), None, Blend::Mult);
    }
    tight.blit(&wide, 0, 0, Blend::Add);
    let up = tight.smoothscale(w, h);
    surf.blit(&up, 0, 0, Blend::Add);
}
