//! A panel's style: how + and - buttons, the marks beside buttons, and the groups are drawn.
//! The first choice in each list is the default. Sizes are for a 768 px square, and scale with the screen.
use crate::util::{Json, Obj};
use serde_json::{json, Value};

pub type Choices = &'static [(&'static str, &'static str)];

pub const CHOICES: [(&str, Choices); 4] = [
    (
        "plus_minus",
        &[
            ("hollow_arrows", "Hollow arrows"),
            ("arrows", "Solid arrows"),
            ("chevrons", "Chevrons"),
            ("plain", "+ and -"),
            ("boxed", "Boxed"),
            ("circled", "Circled"),
            ("soft_keys", "Soft keys"),
            ("bent_arrows", "Bent arrows"),
            ("words", "INC / DEC"),
        ],
    ),
    (
        "marks",
        &[
            ("upright", "Upright"),
            ("lines", "Lines"),
            ("short_lines", "Short lines"),
            ("angled", "Angled lines"),
            ("dots", "Dots"),
            ("none", "None"),
        ],
    ),
    (
        "black_marks",
        &[
            ("12", "Shorter"),
            ("14", "A bit shorter"),
            ("10", "Much shorter"),
            ("18", "Same height"),
            ("short", "Small"),
            ("thin", "Thin"),
            ("hollow", "Hollow"),
            ("split", "Split"),
            ("big_small", "Big and small"),
        ],
    ),
    (
        "groups",
        &[
            ("edge_line", "Line at the edge"),
            ("brackets", "Brackets"),
            ("dividers", "Dividers"),
            ("panels", "Faint panels"),
            ("links", "Links"),
            ("rocker", "Rocker outline"),
            ("slider", "Slider"),
            ("none", "None"),
        ],
    ),
];

pub fn choices(kind: &str) -> Option<Choices> {
    CHOICES.iter().find(|(k, _)| *k == kind).map(|(_, c)| *c)
}

pub fn is_choice(kind: &str, value: &str) -> bool {
    choices(kind).map(|c| c.iter().any(|(n, _)| *n == value)).unwrap_or(false)
}

/// Every style setting, using the default for anything missing or unknown.
pub fn clean(style: &Json) -> Json {
    let mut out = Obj::new();
    for (k, opts) in CHOICES {
        let v = style.get(k).and_then(|v| v.as_str()).filter(|s| opts.iter().any(|(n, _)| n == s)).unwrap_or(opts[0].0);
        out.insert(k.into(), json!(v));
    }
    Value::Object(out)
}

// ---- drawing ----
use crate::canvas::{Rect, Rgb, Surface};
use crate::render::{inner_edge_point, osb_edge_point, rnd, Col, Lay, Painter, EDGE_LINE_PX};

/// (width, height) of the green and black buttons' upright marks.
pub fn mark_sizes(shape: &str) -> ((f64, f64), (f64, f64)) {
    match shape {
        "14" => ((5.0, 18.0), (4.0, 14.0)),
        "10" => ((5.0, 18.0), (4.0, 10.0)),
        "18" => ((5.0, 18.0), (4.0, 18.0)),
        "short" => ((5.0, 18.0), (3.0, 8.0)),
        "thin" => ((6.0, 18.0), (2.0, 18.0)),
        "hollow" => ((5.0, 18.0), (7.0, 18.0)),
        "split" => ((5.0, 18.0), (4.0, 18.0)),
        "big_small" => ((6.0, 22.0), (3.0, 8.0)),
        _ => ((5.0, 18.0), (4.0, 12.0)),
    }
}

pub fn inward(side: char) -> (i32, i32) {
    match side {
        'L' => (1, 0),
        'R' => (-1, 0),
        'T' => (0, 1),
        _ => (0, -1),
    }
}

/// How far the slider moves the labels between + and -.
pub const SLIDER_SHIFT: f64 = 28.0;

pub fn symbol_height(style: &str) -> f64 {
    match style {
        "boxed" => 30.0,
        "circled" => 34.0,
        "soft_keys" => 32.0,
        _ => 20.0,
    }
}

pub fn shade(c: Rgb, k: f64) -> Rgb {
    ((c.0 as f64 * k) as u8, (c.1 as f64 * k) as u8, (c.2 as f64 * k) as u8)
}

fn glyph(p: &Painter, surf: &mut Surface, ch: &str, cx: f64, cy: f64, size: f64, w: f64, ink: Rgb) {
    let (size, w) = (p.px(size), p.px(w));
    surf.fill(ink, Rect::new(rnd(cx - size as f64 / 2.0), rnd(cy - w as f64 / 2.0), size, w));
    if ch == "+" {
        surf.fill(ink, Rect::new(rnd(cx - w as f64 / 2.0), rnd(cy - size as f64 / 2.0), w, size));
    }
}

/// Draw + or - centred on r, in any style except hollow arrows (Painter::symbol draws those).
pub fn draw_symbol(p: &Painter, surf: &mut Surface, ch: &str, r: Rect, color: Col, inverse: bool, style: &str) {
    let (cx, cy) = (r.centerx() as f64, r.centery() as f64);
    let col = p.color(color);
    let ink = if inverse { (0, 0, 0) } else { col };
    let d = if ch == "+" { -1.0 } else { 1.0 };
    if style == "boxed" || style == "soft_keys" {
        let mut bx = Rect::new(0, 0, p.px(38.0), p.px(symbol_height(style)));
        bx.set_center((cx as i32, cy as i32));
        if inverse {
            p.tile(surf, bx, col, 0, 5.0);
        } else if style == "boxed" {
            p.tile(surf, bx, p.dim_of(color), 2, 5.0);
        } else {
            p.tile(surf, bx, shade(p.dim_of(color), 0.42), 0, 5.0);
        }
        glyph(p, surf, ch, cx, cy, if style == "boxed" { 16.0 } else { 18.0 }, 4.0, ink);
        return;
    }
    if style == "circled" {
        surf.draw_circle(if inverse { col } else { (0, 0, 0) }, (cx, cy), p.px(17.0) as f64, 0);
        if !inverse {
            surf.draw_circle(p.dim_of(color), (cx, cy), p.px(17.0) as f64, p.px(2.0));
        }
        glyph(p, surf, ch, cx, cy, 16.0, 4.0, ink);
        return;
    }
    if inverse {
        p.tile(surf, r.inflate(p.px(12.0), p.px(8.0)), col, 0, 5.0);
    }
    if style == "chevrons" {
        let (half, tall) = (p.px(13.0) as f64, p.px(6.0) as f64);
        for k in [0.0, 1.0] {
            surf.draw_lines(
                ink,
                false,
                &[(cx - half, cy - d * tall + k), (cx, cy + d * tall + k), (cx + half, cy - d * tall + k)],
                p.px(4.0),
            );
        }
    } else if style == "plain" {
        glyph(p, surf, ch, cx, cy, 22.0, 5.0, ink);
    } else {
        let (half, tall) = (p.px(12.0) as f64, p.px(9.0) as f64);
        surf.draw_polygon(ink, &[(cx, cy + d * tall), (cx - half, cy - d * tall), (cx + half, cy - d * tall)], 0);
    }
}

/// A line from the edge of the screen that turns the corner and becomes the arrow (side buttons only).
pub fn draw_bent_arrow(
    p: &Painter,
    surf: &mut Surface,
    ch: &str,
    ex: f64,
    ey: f64,
    side: char,
    inset: f64,
    color: Col,
    mark: Rgb,
    inverse: bool,
) {
    let d = if ch == "+" { -1 } else { 1 };
    let inw = inward(side).0;
    let (cx, y, w) = (rnd(ex + inw as f64 * (inset + p.px(10.0) as f64)), rnd(ey), p.px(3.0));
    let mut ink = p.color(color);
    if inverse {
        let mut bx = Rect::new(0, 0, p.px(30.0), p.px(24.0));
        bx.set_center((cx, y + d * p.px(14.0)));
        p.tile(surf, bx, ink, 0, 5.0);
        ink = (0, 0, 0);
    } else {
        let left = rnd(ex).min(cx - 1);
        surf.fill(mark, Rect::new(left, y - w / 2, (rnd(ex) - cx).abs() + 2, w));
        let tip = y + d * p.px(11.0);
        surf.fill(mark, Rect::new(cx - w / 2, y.min(tip), w, (tip - y).abs() + 1));
    }
    let (cx, y, df) = (cx as f64, y as f64, d as f64);
    let (a, b) = (p.px(21.0) as f64, p.px(9.0) as f64);
    surf.draw_polygon(ink, &[(cx, y + df * a), (cx - b, y + df * b), (cx + b, y + df * b)], 0);
}

/// Where an upright mark goes, the same as the app's own mark drawing.
pub fn mark_rect(p: &Painter, ex: f64, ey: f64, side: char, w: i32, h: i32) -> Rect {
    let left = match side {
        'L' => rnd(ex) + p.px(EDGE_LINE_PX) - 1 - w / 2,
        'R' => rnd(ex) - p.px(EDGE_LINE_PX) - (w - 1 - w / 2),
        _ => rnd(ex) - w / 2,
    };
    let top = match side {
        'T' => rnd(ey) + p.px(2.0),
        'B' => rnd(ey) - p.px(2.0) - h,
        _ => rnd(ey) - h / 2,
    };
    Rect::new(left, top, w, h)
}

/// The mark beside a button, in any style except the default one (the app draws that).
pub fn draw_mark(
    p: &Painter,
    surf: &mut Surface,
    ex: f64,
    ey: f64,
    side: char,
    black: bool,
    color: Rgb,
    inset: f64,
    text: &str,
    style: &Json,
) {
    let kind = style["marks"].as_str().unwrap_or("upright");
    let shape = style["black_marks"].as_str().unwrap_or("12");
    let (dx, dy) = inward(side);
    let (ex, ey) = (rnd(ex), rnd(ey));
    if kind == "none" {
        return;
    }
    if kind == "dots" {
        let at = p.px(EDGE_LINE_PX);
        surf.draw_circle(
            color,
            ((ex + dx * at) as f64, (ey + dy * at) as f64),
            p.px(if black { 4.0 } else { 5.0 }) as f64,
            0,
        );
        return;
    }
    if kind == "lines" || kind == "short_lines" || kind == "angled" {
        let length = if kind == "short_lines" { p.px(EDGE_LINE_PX) } else { p.px(6.0).max(rnd(inset) - p.px(8.0)) };
        let mut end = (ex + dx * length, ey + dy * length);
        if kind == "angled" {
            let length = p.px(if black { 14.0 } else { 24.0 });
            let sgn = match text {
                "+" => -1,
                "-" => 1,
                _ => 0,
            };
            let slope = if dx != 0 { sgn * p.px(if black { 5.0 } else { 9.0 }) } else { 0 };
            end = (ex + dx * length, ey + dy * length + slope);
        }
        surf.draw_line(color, (ex as f64, ey as f64), (end.0 as f64, end.1 as f64), p.px(3.0));
        return;
    }
    let sizes = mark_sizes(shape);
    let (w, h) = if black { sizes.1 } else { sizes.0 };
    let r = mark_rect(p, ex as f64, ey as f64, side, p.px(w), p.px(h));
    if black && shape == "hollow" {
        surf.fill((0, 0, 0), r);
        surf.draw_rect(color, r, p.px(1.0));
    } else if black && shape == "split" {
        let part = p.px(6.0);
        surf.fill((0, 0, 0), r);
        surf.fill(color, Rect::new(r.x, r.y, r.w, part));
        surf.fill(color, Rect::new(r.x, r.bottom() - part, r.w, part));
    } else {
        surf.fill(color, r);
    }
}

/// (x, y, side) at the edge of the screen for a button such as "4" or "i4".
pub fn edge_point(bid: &str, s: f64, lay: &Lay) -> (f64, f64, char) {
    match bid.strip_prefix('i') {
        Some(n) => inner_edge_point(n.parse().unwrap_or(1), s, lay),
        None => osb_edge_point(bid.parse().unwrap_or(1), s, lay),
    }
}

/// (where along its side, where across it) for an edge point: y and x on the left and right, x and y on the top and
/// bottom rows.
pub fn along(p: (f64, f64, char)) -> (f64, f64) {
    if p.2 == 'L' || p.2 == 'R' {
        (p.1, p.0)
    } else {
        (p.0, p.1)
    }
}
