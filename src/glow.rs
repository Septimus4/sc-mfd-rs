//! The page's glow, worked out again only where the page changed.
//!
//! `render::apply_glow` is a blur over the whole page, and by far the dearest thing the app draws. In flight something
//! small changes on nearly every frame (a digit of the speed), so this keeps every step of the last blur and redoes
//! only the part of each row that the change reaches. The picture is exactly apply_glow's: the tests hold the two together.
use crate::canvas::{
    add_px, add_rows, area_taps, lerp_rows, linear_taps, scale_px, shrink_row, stretch_row, sum_rows, AreaTaps,
    LinearTaps, Surface,
};

/// Part of a row: from the first pixel up to, but not including, the second. Nothing if they're the same.
type Part = (usize, usize);

fn both(a: Part, b: Part) -> Part {
    match (a.0 < a.1, b.0 < b.1) {
        (true, true) => (a.0.min(b.0), a.1.max(b.1)),
        (true, false) => a,
        _ => b,
    }
}

/// The part of a row that `part` of it reaches, once the row's `from` pixels have become `to` (and a little more).
fn reach(part: Part, from: usize, to: usize) -> Part {
    if part.0 >= part.1 {
        return (0, 0);
    }
    let k = to as f64 / from as f64;
    let spare = k.ceil() as usize + 1;
    let (a, b) = ((part.0 as f64 * k) as usize, (part.1 as f64 * k).ceil() as usize);
    (a.saturating_sub(spare), (b + spare).min(to))
}

/// A step's picture, and which part of each row is different from last time.
#[derive(Default)]
struct Step {
    w: usize,
    px: Vec<u32>,
    new: Vec<Part>,
}

impl Step {
    fn new(w: usize, h: usize) -> Step {
        Step { w, px: vec![0; w * h], new: vec![(0, w); h] }
    }

    fn row(&self, y: usize) -> &[u32] {
        &self.px[y * self.w..(y + 1) * self.w]
    }

    /// Work out the part of each row that `due` says may have changed, and note what did. `make` is given the row, and
    /// the first pixel it has to fill.
    fn redo(
        &mut self,
        all: bool,
        line: &mut Vec<u32>,
        due: impl Fn(usize) -> Part,
        make: impl Fn(usize, usize, &mut [u32]),
    ) {
        line.resize(line.len().max(self.w), 0);
        for (y, row) in self.px.chunks_exact_mut(self.w).enumerate() {
            let (a, b) = if all { (0, self.w) } else { due(y) };
            self.new[y] = (0, 0);
            if a >= b {
                continue;
            }
            let (row, line) = (&mut row[a..b], &mut line[..b - a]);
            make(y, a, line);
            self.new[y] = if all { (a, b) } else { difference(row, line, a) };
            if self.new[y].0 < self.new[y].1 {
                row.copy_from_slice(line);
            }
        }
    }
}

/// Where these two differ, counted from `at`.
fn difference(a: &[u32], b: &[u32], at: usize) -> Part {
    if a == b {
        return (0, 0);
    }
    let first = a.iter().zip(b).position(|(a, b)| a != b).unwrap_or(0);
    let last = a.iter().zip(b).rposition(|(a, b)| a != b).unwrap_or(0);
    (at + first, at + last + 1)
}

/// How each size becomes the next. "Third" and "wide" are the two blurs: a third of the page, and a tenth of that.
#[derive(Default)]
struct Taps {
    page_to_third: (AreaTaps, AreaTaps),
    third_to_wide: (AreaTaps, AreaTaps),
    wide_to_third: (LinearTaps, LinearTaps),
    third_to_page: (LinearTaps, LinearTaps),
}

#[derive(Default)]
pub struct Glow {
    size: (i32, i32),
    strength: f64,
    taps: Taps,
    page: Step,
    narrow: Step,
    third: Step,
    thin: Step,
    wide: Step,
    wide_across: Step,
    wide_third: Step,
    halo: Step,
    halo_across: Step,
    done: Step,
    line: Vec<u32>,
}

impl Glow {
    /// Add the glow to this page. False when both are as they were last time.
    pub fn apply(&mut self, page: &Surface, strength: f64) -> bool {
        let strength = strength.max(0.0);
        let all = self.size != (page.w, page.h) || self.strength != strength;
        if self.size != (page.w, page.h) {
            self.resize(page.w, page.h);
        }
        self.strength = strength;
        let line = &mut self.line;
        self.page.new.resize(page.h as usize, (0, 0));
        // the page itself is compared where it is: most of it is the same, so there's nothing to copy
        let wide = page.w as usize;
        for ((new, old), row) in
            self.page.new.iter_mut().zip(self.page.px.chunks_exact_mut(wide)).zip(page.px.chunks_exact(wide))
        {
            *new = if all { (0, wide) } else { difference(old, row, 0) };
            old[new.0..new.1].copy_from_slice(&row[new.0..new.1]);
        }
        if self.page.new.iter().all(|(a, b)| a >= b) {
            return false;
        }
        let page = &self.page;
        if strength <= 0.0 {
            self.done.redo(all, line, |y| page.new[y], |y, x, out| out.copy_from_slice(&page.row(y)[x..][..out.len()]));
            return true;
        }
        let t = &self.taps;
        let summed = |s: &Step, (first, weights): &(usize, Vec<u32>)| {
            s.new[*first..first + weights.len()].iter().fold((0, 0), |a, b| both(a, *b))
        };
        let between = |s: &Step, (a, b, _): &(usize, usize, u32)| both(s.new[*a], s.new[*b]);
        let level = |k: f64| (255.0 * (k * strength).min(1.0)) as u32;
        let (tight_k, wide_k) = (level(crate::render::GLOW_TIGHT), level(crate::render::GLOW_WIDE));
        let shrink = |to: &mut Step, line: &mut Vec<u32>, from: &Step, taps: &AreaTaps| {
            let w = to.w;
            let due = |y: usize| reach(from.new[y], from.w, w);
            to.redo(all, line, due, |y, x, out| shrink_row(from.row(y), &taps[x..x + out.len()], out));
        };
        let sum = |to: &mut Step, line: &mut Vec<u32>, from: &Step, taps: &AreaTaps| {
            let due = |y: usize| summed(from, &taps[y]);
            to.redo(all, line, due, |y, x, out| sum_rows(&from.px, from.w, &taps[y], x, out));
        };
        let stretch = |to: &mut Step, line: &mut Vec<u32>, from: &Step, taps: &LinearTaps| {
            let w = to.w;
            let due = |y: usize| reach(from.new[y], from.w, w);
            to.redo(all, line, due, |y, x, out| stretch_row(from.row(y), &taps[x..x + out.len()], out));
        };
        let blend = |from: &Step, (a, b, t): &(usize, usize, u32), x: usize, out: &mut [u32]| {
            lerp_rows(&from.row(*a)[x..], &from.row(*b)[x..], *t, out);
        };

        shrink(&mut self.narrow, line, page, &t.page_to_third.0);
        sum(&mut self.third, line, &self.narrow, &t.page_to_third.1);
        shrink(&mut self.thin, line, &self.third, &t.third_to_wide.0);
        sum(&mut self.wide, line, &self.thin, &t.third_to_wide.1);
        stretch(&mut self.wide_across, line, &self.wide, &t.wide_to_third.0);
        let (from, taps) = (&self.wide_across, &t.wide_to_third.1);
        self.wide_third.redo(all, line, |y| between(from, &taps[y]), |y, x, out| blend(from, &taps[y], x, out));
        let (tight, wide) = (&self.third, &self.wide_third);
        self.halo.redo(
            all,
            line,
            |y| both(tight.new[y], wide.new[y]),
            |y, x, out| {
                for ((o, a), b) in out.iter_mut().zip(&tight.row(y)[x..]).zip(&wide.row(y)[x..]) {
                    *o = add_px(scale_px(*a, tight_k), scale_px(*b, wide_k));
                }
            },
        );
        stretch(&mut self.halo_across, line, &self.halo, &t.third_to_page.0);
        let (from, taps) = (&self.halo_across, &t.third_to_page.1);
        self.done.redo(
            all,
            line,
            |y| both(page.new[y], between(from, &taps[y])),
            |y, x, out| {
                blend(from, &taps[y], x, out);
                add_rows(out, &page.row(y)[x..]);
            },
        );
        true
    }

    /// The part of each row that the last `apply` changed in the picture.
    pub fn changed(&self) -> &[Part] {
        &self.done.new
    }

    /// The page with its glow, as of the last `apply`.
    pub fn picture(&self) -> &[u32] {
        &self.done.px
    }

    fn resize(&mut self, w: i32, h: i32) {
        self.size = (w, h);
        let third = ((w / 3).max(1), (h / 3).max(1));
        let wide = ((w / 10).max(1), (h / 10).max(1));
        self.taps = Taps {
            page_to_third: (area_taps(w, third.0), area_taps(h, third.1)),
            third_to_wide: (area_taps(third.0, wide.0), area_taps(third.1, wide.1)),
            wide_to_third: (linear_taps(wide.0, third.0), linear_taps(wide.1, third.1)),
            third_to_page: (linear_taps(third.0, w), linear_taps(third.1, h)),
        };
        let step = |w: i32, h: i32| Step::new(w as usize, h as usize);
        self.page = step(w, h);
        self.narrow = step(third.0, h);
        self.third = step(third.0, third.1);
        self.thin = step(wide.0, third.1);
        self.wide = step(wide.0, wide.1);
        self.wide_across = step(third.0, wide.1);
        self.wide_third = step(third.0, third.1);
        self.halo = step(third.0, third.1);
        self.halo_across = step(w, third.1);
        self.done = step(w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Rect;
    use crate::render::apply_glow;

    /// However the page, its size or the strength changes, the kept glow is the same picture as a new one.
    #[test]
    fn a_kept_glow_is_the_same_as_a_new_one() {
        let mut glow = Glow::default();
        let mut seed = 7u32;
        let mut any = |n: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) % n as u32) as i32
        };
        for (w, h) in [(90, 90), (200, 131), (131, 200), (320, 320), (7, 5)] {
            let mut page = Surface::new(w, h);
            for step in 0..40 {
                let c = (any(256) as u8, any(256) as u8, any(256) as u8);
                let r = Rect::new(any(w), any(h), 1 + any(w / 3 + 1), 1 + any(h / 6 + 1));
                match step % 8 {
                    3 => {}                       // nothing new
                    6 => page.fill((0, 0, 0), r), // something goes
                    7 => page.put(any(w), any(h), 0xffffff),
                    _ => page.fill(c, r),
                }
                let strength = [1.0, 1.0, 0.4, 0.0, 2.5][step / 8];
                let old = glow.picture().to_vec();
                let new = glow.apply(&page, strength);
                let mut fresh = page.clone();
                apply_glow(&mut fresh, strength);
                assert!(glow.picture() == &fresh.px[..], "{w}x{h}, step {step}, strength {strength}");
                for (y, (a, b)) in glow.changed().iter().enumerate().filter(|_| new && step > 0) {
                    let (from, to) = (y * w as usize, (y + 1) * w as usize);
                    assert!(glow.picture()[from..from + a] == old[from..from + a], "row {y} before {a}");
                    assert!(*b == 0 || glow.picture()[from + b..to] == old[from + b..to], "row {y} after {b}");
                }
                assert!(new || step % 8 != 0 || step == 0 || strength == 1.0);
                assert!(!glow.apply(&page, strength), "the same page again isn't new");
            }
        }
    }
}
