//! A small software canvas, with just what the drawing code needs from pygame: integer rectangles that behave like
//! pygame.Rect, plain RGB surfaces, fills and blits with add/multiply blending, aliased lines, polygons and circles,
//! smooth scaling and PNG output.

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn f(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x as i32, y as i32, w as i32, h as i32)
    }
    pub fn left(&self) -> i32 {
        self.x
    }
    pub fn top(&self) -> i32 {
        self.y
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn centerx(&self) -> i32 {
        self.x + self.w / 2
    }
    pub fn centery(&self) -> i32 {
        self.y + self.h / 2
    }
    pub fn center(&self) -> (i32, i32) {
        (self.centerx(), self.centery())
    }

    /// Put the rectangle's anchor (a pygame.Rect attribute name, such as "midleft") at a point.
    pub fn anchored(mut self, anchor: &str, p: (i32, i32)) -> Rect {
        let (x, y) = p;
        match anchor {
            "topleft" => {
                self.x = x;
                self.y = y;
            }
            "topright" => {
                self.x = x - self.w;
                self.y = y;
            }
            "bottomleft" => {
                self.x = x;
                self.y = y - self.h;
            }
            "bottomright" => {
                self.x = x - self.w;
                self.y = y - self.h;
            }
            "midleft" => {
                self.x = x;
                self.y = y - self.h / 2;
            }
            "midright" => {
                self.x = x - self.w;
                self.y = y - self.h / 2;
            }
            "midtop" => {
                self.x = x - self.w / 2;
                self.y = y;
            }
            "midbottom" => {
                self.x = x - self.w / 2;
                self.y = y - self.h;
            }
            _ => {
                self.x = x - self.w / 2;
                self.y = y - self.h / 2;
            }
        }
        self
    }

    pub fn set_left(&mut self, v: i32) {
        self.x = v;
    }
    pub fn set_right(&mut self, v: i32) {
        self.x = v - self.w;
    }
    pub fn set_top(&mut self, v: i32) {
        self.y = v;
    }
    pub fn set_bottom(&mut self, v: i32) {
        self.y = v - self.h;
    }
    pub fn set_centerx(&mut self, v: i32) {
        self.x = v - self.w / 2;
    }
    pub fn set_centery(&mut self, v: i32) {
        self.y = v - self.h / 2;
    }
    pub fn set_center(&mut self, c: (i32, i32)) {
        self.set_centerx(c.0);
        self.set_centery(c.1);
    }

    /// Grow (or shrink) around the centre, as pygame does: the corner moves by half, rounded toward zero.
    pub fn inflate(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x - dx / 2, self.y - dy / 2, self.w + dx, self.h + dy)
    }
    pub fn move_ip(&mut self, dx: i32, dy: i32) {
        self.x += dx;
        self.y += dy;
    }
    pub fn colliderect(&self, o: &Rect) -> bool {
        self.x < o.right()
            && o.x < self.right()
            && self.y < o.bottom()
            && o.y < self.bottom()
            && self.w > 0
            && self.h > 0
            && o.w > 0
            && o.h > 0
    }
    pub fn collidepoint(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn clip(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        if x1 <= x0 || y1 <= y0 {
            Rect::new(x0, y0, 0, 0)
        } else {
            Rect::new(x0, y0, x1 - x0, y1 - y0)
        }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        Rect::new(x0, y0, self.right().max(o.right()) - x0, self.bottom().max(o.bottom()) - y0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    Copy,
    Add,
    Mult,
}

/// A plain RGB image. Pixels are 0x00RRGGBB, which is also what Windows wants for a 32-bit DIB.
#[derive(Clone)]
pub struct Surface {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    /// Drawing only changes pixels inside this (pygame's set_clip).
    pub clip: Rect,
}

#[inline]
pub fn pack(c: Rgb) -> u32 {
    ((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32
}

#[inline]
pub fn unpack(p: u32) -> Rgb {
    ((p >> 16) as u8, (p >> 8) as u8, p as u8)
}

#[inline]
fn add8(a: u32, b: u32) -> u32 {
    (a + b).min(255)
}

#[inline]
fn mul8(a: u32, b: u32) -> u32 {
    (a * b + 255) >> 8
}

#[inline]
fn blend_px(d: u32, s: u32, mode: Blend) -> u32 {
    match mode {
        Blend::Copy => s,
        Blend::Add => {
            let r = add8((d >> 16) & 255, (s >> 16) & 255);
            let g = add8((d >> 8) & 255, (s >> 8) & 255);
            let b = add8(d & 255, s & 255);
            (r << 16) | (g << 8) | b
        }
        Blend::Mult => {
            let r = mul8((d >> 16) & 255, (s >> 16) & 255);
            let g = mul8((d >> 8) & 255, (s >> 8) & 255);
            let b = mul8(d & 255, s & 255);
            (r << 16) | (g << 8) | b
        }
    }
}

impl Surface {
    pub fn new(w: i32, h: i32) -> Surface {
        let (w, h) = (w.max(1), h.max(1));
        Surface { w, h, px: vec![0; (w * h) as usize], clip: Rect::new(0, 0, w, h) }
    }

    pub fn set_clip(&mut self, r: Option<Rect>) {
        self.clip = r.map(|r| r.clip(&self.rect())).unwrap_or(self.rect());
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: u32) {
        if self.clip.collidepoint(x, y) {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    pub fn fill_all(&mut self, c: Rgb) {
        let p = pack(c);
        self.px.iter_mut().for_each(|x| *x = p);
    }

    pub fn fill(&mut self, c: Rgb, r: Rect) {
        self.fill_blend(c, Some(r), Blend::Copy)
    }

    pub fn fill_blend(&mut self, c: Rgb, r: Option<Rect>, mode: Blend) {
        let r = r.unwrap_or(self.rect()).clip(&self.clip);
        let s = pack(c);
        for y in r.y..r.bottom() {
            let row = (y * self.w) as usize;
            for x in r.x..r.right() {
                let i = row + x as usize;
                self.px[i] = blend_px(self.px[i], s, mode);
            }
        }
    }

    /// Copy (or blend) another surface onto this one with its top left at (x, y).
    pub fn blit(&mut self, src: &Surface, x: i32, y: i32, mode: Blend) {
        self.blit_area(src, x, y, src.rect(), mode)
    }

    pub fn blit_area(&mut self, src: &Surface, x: i32, y: i32, area: Rect, mode: Blend) {
        let area = area.clip(&src.rect());
        let dst = Rect::new(x, y, area.w, area.h).clip(&self.clip);
        let (ox, oy) = (area.x + dst.x - x, area.y + dst.y - y);
        for row in 0..dst.h {
            let di = ((dst.y + row) * self.w + dst.x) as usize;
            let si = ((oy + row) * src.w + ox) as usize;
            let n = dst.w as usize;
            if mode == Blend::Copy {
                self.px[di..di + n].copy_from_slice(&src.px[si..si + n]);
            } else {
                for k in 0..n {
                    self.px[di + k] = blend_px(self.px[di + k], src.px[si + k], mode);
                }
            }
        }
    }

    /// A copy of part of this surface.
    pub fn sub(&self, r: Rect) -> Surface {
        let r = r.clip(&self.rect());
        let mut out = Surface::new(r.w, r.h);
        out.blit_area(self, 0, 0, r, Blend::Copy);
        out
    }

    /// Mix a color in with this coverage (0-255), as anti-aliased text is drawn.
    #[inline]
    pub fn mix(&mut self, x: i32, y: i32, c: Rgb, a: u8) {
        if a == 0 || !self.clip.collidepoint(x, y) {
            return;
        }
        let i = (y * self.w + x) as usize;
        if a == 255 {
            self.px[i] = pack(c);
            return;
        }
        let (dr, dg, db) = unpack(self.px[i]);
        let a = a as u32;
        let m = |d: u8, s: u8| ((s as u32 * a + d as u32 * (255 - a) + 127) / 255) as u8;
        self.px[i] = pack((m(dr, c.0), m(dg, c.1), m(db, c.2)));
    }

    fn hline(&mut self, x0: i32, x1: i32, y: i32, c: u32) {
        if y < self.clip.y || y >= self.clip.bottom() {
            return;
        }
        let (a, b) = (x0.min(x1).max(self.clip.x), x0.max(x1).min(self.clip.right() - 1));
        if a > b {
            return;
        }
        let row = (y * self.w) as usize;
        self.px[row + a as usize..=row + b as usize].iter_mut().for_each(|p| *p = c);
    }

    // ---- shapes, as pygame.draw makes them (aliased) ----

    pub fn draw_rect(&mut self, c: Rgb, r: Rect, width: i32) {
        if width <= 0 {
            self.fill(c, r);
            return;
        }
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let w = width.min(r.w / 2 + 1).min(r.h / 2 + 1).max(1);
        if width * 2 >= r.w || width * 2 >= r.h {
            self.fill(c, r);
            return;
        }
        self.fill(c, Rect::new(r.x, r.y, r.w, w));
        self.fill(c, Rect::new(r.x, r.bottom() - w, r.w, w));
        self.fill(c, Rect::new(r.x, r.y, w, r.h));
        self.fill(c, Rect::new(r.right() - w, r.y, w, r.h));
    }

    /// A one pixel line (Bresenham), both ends included.
    fn line1(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32) {
        let (mut x, mut y) = (x0, y0);
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.put(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// A line of some width. Like pygame, a thick line is drawn as parallel one-pixel lines, side by side across the
    /// line's thinner direction.
    pub fn draw_line(&mut self, c: Rgb, a: (f64, f64), b: (f64, f64), width: i32) {
        if width < 1 {
            return;
        }
        let p = pack(c);
        let (x0, y0, x1, y1) = (a.0 as i32, a.1 as i32, b.0 as i32, b.1 as i32);
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        for k in 0..width {
            let off = k - (width - 1) / 2;
            if steep {
                self.line1(x0 + off, y0, x1 + off, y1, p);
            } else {
                self.line1(x0, y0 + off, x1, y1 + off, p);
            }
        }
    }

    pub fn draw_lines(&mut self, c: Rgb, closed: bool, pts: &[(f64, f64)], width: i32) {
        if pts.len() < 2 {
            return;
        }
        for w in pts.windows(2) {
            self.draw_line(c, w[0], w[1], width);
        }
        if closed && pts.len() > 2 {
            self.draw_line(c, pts[pts.len() - 1], pts[0], width);
        }
        // round off the joints of thick lines, as pygame does
        if width > 2 {
            let r = ((width - 1) / 2) as f64;
            for (i, p) in pts.iter().enumerate() {
                if closed || (i > 0 && i + 1 < pts.len()) {
                    self.draw_circle(c, (p.0.round(), p.1.round()), r, 0);
                }
            }
        }
    }

    /// A polygon: filled (width 0) or outlined.
    pub fn draw_polygon(&mut self, c: Rgb, pts: &[(f64, f64)], width: i32) {
        if pts.len() < 3 {
            self.draw_lines(c, false, pts, width.max(1));
            return;
        }
        if width > 0 {
            self.draw_lines(c, true, pts, width);
            return;
        }
        let p = pack(c);
        let ipts: Vec<(i32, i32)> = pts.iter().map(|q| (q.0 as i32, q.1 as i32)).collect();
        let miny = ipts.iter().map(|q| q.1).min().unwrap().max(0);
        let maxy = ipts.iter().map(|q| q.1).max().unwrap().min(self.h - 1);
        let maxy_all = ipts.iter().map(|q| q.1).max().unwrap();
        let n = ipts.len();
        let mut xs: Vec<i32> = Vec::with_capacity(n);
        for y in miny..=maxy {
            xs.clear();
            for i in 0..n {
                let (ax, ay) = ipts[i];
                let (bx, by) = ipts[(i + 1) % n];
                let (ax, ay, bx, by) = if ay <= by { (ax, ay, bx, by) } else { (bx, by, ax, ay) };
                if ay == by {
                    continue;
                }
                if y >= ay && y < by || (y == maxy_all && y == by) {
                    let x = ax as f64 + (y - ay) as f64 * (bx - ax) as f64 / (by - ay) as f64;
                    xs.push(x.round() as i32);
                }
            }
            xs.sort();
            for pair in xs.chunks(2) {
                if pair.len() == 2 {
                    self.hline(pair[0], pair[1], y, p);
                }
            }
        }
        // the outline too, so thin slivers and flat edges are never lost
        for i in 0..n {
            let (a, b) = (ipts[i], ipts[(i + 1) % n]);
            self.line1(a.0, a.1, b.0, b.1, p);
        }
    }

    /// A circle: filled (width 0) or a ring `width` pixels thick, inside the radius. Like pygame's, it covers the
    /// pixels from centre - radius to centre + radius - 1.
    pub fn draw_circle(&mut self, c: Rgb, center: (f64, f64), radius: f64, width: i32) {
        let r = radius as i32;
        let (cx, cy) = (center.0 as i32, center.1 as i32);
        let p = pack(c);
        if r < 1 {
            if width == 0 {
                self.put(cx, cy, p);
            }
            return;
        }
        let ro2 = (r * r) as f64;
        let inner = if width <= 0 || width >= r { 0 } else { r - width };
        let ri2 = (inner * inner) as f64;
        for dy in -r..r {
            let fy = dy as f64 + 0.5;
            if fy * fy > ro2 {
                continue;
            }
            let xo = (ro2 - fy * fy).sqrt();
            let (a, b) = ((-xo + 0.5).floor() as i32, (xo - 0.5).ceil() as i32 - 1);
            if inner == 0 || fy * fy >= ri2 {
                self.hline(cx + a, cx + b, cy + dy, p);
            } else {
                let xi = (ri2 - fy * fy).sqrt();
                let (ia, ib) = ((-xi + 0.5).floor() as i32, (xi - 0.5).ceil() as i32 - 1);
                self.hline(cx + a, cx + ia - 1, cy + dy, p);
                self.hline(cx + ib + 1, cx + b, cy + dy, p);
            }
        }
    }

    // ---- scaling ----

    /// Smooth scaling as pygame.transform.smoothscale does it: area averaging to shrink, bilinear to grow.
    pub fn smoothscale(&self, w: i32, h: i32) -> Surface {
        let (w, h) = (w.max(1), h.max(1));
        let tmp = if w <= self.w { self.shrink_x(w) } else { self.expand_x(w) };
        if h <= self.h {
            tmp.shrink_y(h)
        } else {
            tmp.expand_y(h)
        }
    }

    fn shrink_x(&self, w: i32) -> Surface {
        if w == self.w {
            return self.clone();
        }
        let mut out = Surface::new(w, self.h);
        let taps = area_taps(self.w, w);
        for y in 0..self.h as usize {
            let row = &self.px[y * self.w as usize..(y + 1) * self.w as usize];
            let dst = &mut out.px[y * w as usize..(y + 1) * w as usize];
            for (x, (start, weights)) in taps.iter().enumerate() {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for (k, wgt) in weights.iter().enumerate() {
                    let p = row[start + k];
                    r += (p >> 16 & 0xFF) * wgt;
                    g += (p >> 8 & 0xFF) * wgt;
                    b += (p & 0xFF) * wgt;
                }
                dst[x] = (r >> 16) << 16 | (g >> 16) << 8 | (b >> 16);
            }
        }
        out
    }

    fn shrink_y(&self, h: i32) -> Surface {
        if h == self.h {
            return self.clone();
        }
        let w = self.w as usize;
        let mut out = Surface::new(self.w, h);
        let taps = area_taps(self.h, h);
        let mut acc = vec![0u32; w * 3];
        for (y, (start, weights)) in taps.iter().enumerate() {
            acc.iter_mut().for_each(|v| *v = 0);
            for (k, wgt) in weights.iter().enumerate() {
                let row = &self.px[(start + k) * w..(start + k + 1) * w];
                for (x, p) in row.iter().enumerate() {
                    acc[x * 3] += (p >> 16 & 0xFF) * wgt;
                    acc[x * 3 + 1] += (p >> 8 & 0xFF) * wgt;
                    acc[x * 3 + 2] += (p & 0xFF) * wgt;
                }
            }
            let dst = &mut out.px[y * w..(y + 1) * w];
            for (x, d) in dst.iter_mut().enumerate() {
                *d = (acc[x * 3] >> 16) << 16 | (acc[x * 3 + 1] >> 16) << 8 | (acc[x * 3 + 2] >> 16);
            }
        }
        out
    }

    fn expand_x(&self, w: i32) -> Surface {
        let mut out = Surface::new(w, self.h);
        let taps = linear_taps(self.w, w);
        for y in 0..self.h as usize {
            let row = &self.px[y * self.w as usize..(y + 1) * self.w as usize];
            let dst = &mut out.px[y * w as usize..(y + 1) * w as usize];
            for (d, (x0, x1, t)) in dst.iter_mut().zip(taps.iter()) {
                *d = lerp_px(row[*x0], row[*x1], *t);
            }
        }
        out
    }

    fn expand_y(&self, h: i32) -> Surface {
        let w = self.w as usize;
        let mut out = Surface::new(self.w, h);
        let taps = linear_taps(self.h, h);
        for (y, (y0, y1, t)) in taps.iter().enumerate() {
            let (a, b) = (&self.px[y0 * w..(y0 + 1) * w], &self.px[y1 * w..(y1 + 1) * w]);
            let dst = &mut out.px[y * w..(y + 1) * w];
            for x in 0..w {
                dst[x] = lerp_px(a[x], b[x], *t);
            }
        }
        out
    }

    /// Nearest-neighbour scaling (pygame.transform.scale).
    pub fn scale(&self, w: i32, h: i32) -> Surface {
        let mut out = Surface::new(w, h);
        for y in 0..out.h {
            let sy = (y as i64 * self.h as i64 / out.h as i64) as i32;
            for x in 0..out.w {
                let sx = (x as i64 * self.w as i64 / out.w as i64) as i32;
                out.px[(y * out.w + x) as usize] = self.px[(sy * self.w + sx) as usize];
            }
        }
        out
    }

    // ---- output ----

    pub fn rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let (r, g, b) = unpack(*p);
            out.extend_from_slice(&[r, g, b, 255]);
        }
        out
    }

    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut wr) = enc.write_header() {
                let mut data = Vec::with_capacity(self.px.len() * 3);
                for p in &self.px {
                    let (r, g, b) = unpack(*p);
                    data.extend_from_slice(&[r, g, b]);
                }
                let _ = wr.write_image_data(&data);
            }
        }
        out
    }
}

/// Area averaging from n to m (m < n): for each output pixel, its first source pixel and the weights of the ones it
/// covers, in 1/65536ths that add up to exactly 65536.
fn area_taps(n: i32, m: i32) -> Vec<(usize, Vec<u32>)> {
    let ratio = n as f64 / m as f64;
    (0..m)
        .map(|x| {
            let a = x as f64 * ratio;
            let b = a + ratio;
            let first = a.floor() as i32;
            let mut ws: Vec<f64> = Vec::new();
            let mut i = first;
            while (i as f64) < b && i < n {
                ws.push((((i + 1) as f64).min(b) - (i as f64).max(a)).max(0.0));
                i += 1;
            }
            let tot: f64 = ws.iter().sum::<f64>().max(1e-9);
            let mut fixed: Vec<u32> = ws.iter().map(|w| (w / tot * 65536.0).floor() as u32).collect();
            let short = 65536 - fixed.iter().sum::<u32>().min(65536);
            if let Some(big) = fixed.iter_mut().max() {
                *big += short;
            }
            (first as usize, fixed)
        })
        .collect()
}

/// Bilinear from n to m (m > n): for each output pixel, its two source pixels and how far it is between them (0-256).
fn linear_taps(n: i32, m: i32) -> Vec<(usize, usize, u32)> {
    let scale = n as f64 / m as f64;
    (0..m)
        .map(|x| {
            let sx = ((x as f64 + 0.5) * scale - 0.5).max(0.0);
            let x0 = (sx.floor() as i32).min(n - 1);
            let x1 = (x0 + 1).min(n - 1);
            (x0 as usize, x1 as usize, ((sx - x0 as f64) * 256.0).round() as u32)
        })
        .collect()
}

#[inline]
fn lerp_px(a: u32, b: u32, t: u32) -> u32 {
    let u = 256 - t;
    let c = |s: u32| ((a >> s & 0xFF) * u + (b >> s & 0xFF) * t + 128) >> 8;
    c(16) << 16 | c(8) << 8 | c(0)
}
