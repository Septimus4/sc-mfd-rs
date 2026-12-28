//! Draws the widgets in the middle of the screen. layout.rs works out where they go.
//!
//! Ship widgets are only shown while you're in a ship, because the game only sends their data then.
use crate::canvas::{Rect, Rgb, Surface};
use crate::core::Core;
use crate::gamelog::GameLogState;
use crate::hangar::{self, HState, HangarStatus};
use crate::pages::{
    caps_text, caution_style, draw_hangar_lights, fit_rows, hangar_closing, power_style, row_height, status_tile,
    temp_color, word_row, ShipPage, FEW_CAUTIONS, IFCS_ROW, LIT, POWER_ROWS, ROW_LAYOUTS, SHIP_ANNUN_ROWS, SOFT_LIGHT,
    SYS_ANNUN_ROWS,
};
use crate::render::{rnd, Painter, BOX};
use crate::telemetry::ShipData;
use crate::{layout, util};
use serde_json::Value as Json;

/// How wide the numbers of a `values` row are taken to be, so they don't move about as they change.
const USUAL: &str = "0000";
const HULL_LOW: f64 = 0.5;
const HULL_VERY_LOW: f64 = 0.25;

/// Where one widget goes, in pixels. k makes it smaller or larger (p.scale already includes it).
pub struct Spot<'a> {
    pub page: &'a ShipPage,
    pub c: &'a Core,
    pub gl: Option<&'a GameLogState>,
    pub item: &'a Json,
    pub sw: f64,
    pub widest: f64,
    pub k: f64,
    pub u: f64,
    pub top: f64,
    pub bottom: f64,
    pub x: f64,
    pub y: f64,
}

impl<'a> Spot<'a> {
    fn p(&self) -> &Painter {
        &self.c.paint
    }
    fn tel(&self) -> &ShipData {
        self.c.tel()
    }
    fn in_ship(&self) -> bool {
        let t = self.tel();
        t.live && t.ship.is_some()
    }
}

/// Draw every widget in one area.
pub fn draw_area(page: &ShipPage, c: &Core, s: &mut Surface, gl: Option<&GameLogState>, name: &str) {
    let items = layout::area_items(&page.widgets, name);
    let Ok(spots) = layout::arrange(name, &items) else { return };
    let p = &c.paint;
    let sw = s.w as f64;
    let area = layout::area(name);
    let pixels = |y: f64| if name == "middle" && y == area.start { sw * 0.26 + p.px(12.0) as f64 } else { sw * y };
    for (item, (top, bottom)) in items.iter().zip(spots) {
        let scale = p.scale.get();
        let k = layout::SIZES.iter().find(|(n, _)| Some(*n) == item["size"].as_str()).map(|x| x.1).unwrap_or(1.0);
        let (t, b) = (pixels(top), pixels(bottom));
        let spot = Spot {
            page,
            c,
            gl,
            item,
            sw,
            widest: sw * area.width,
            k,
            u: sw * k,
            top: t,
            bottom: b,
            x: sw / 2.0,
            y: (t + b) / 2.0,
        };
        p.scale.set(scale * k);
        draw(&spot, s, item["type"].as_str().unwrap_or(""));
        p.scale.set(scale);
    }
}

fn draw(spot: &Spot, s: &mut Surface, kind: &str) {
    match kind {
        "ship" => draw_ship(spot, s),
        "warnings" => draw_warnings(spot, s),
        "cautions" => draw_cautions(spot, s),
        "power" => draw_power(spot, s),
        "modes" => draw_modes(spot, s),
        "flight" => draw_flight(spot, s),
        "heading" => draw_heading(spot, s),
        "fuel" => draw_fuel(spot, s),
        "boost" => draw_boost(spot, s),
        "quantum" => draw_quantum(spot, s),
        "mode" => draw_mode(spot, s),
        "jump" => draw_jump(spot, s),
        "shields" => draw_shields(spot, s),
        "where" => draw_where(spot, s),
        "body" => draw_body(spot, s),
        "contract" => draw_contract(spot, s),
        "landing" => draw_landing(spot, s),
        "weapons" => draw_weapons(spot, s),
        "countermeasures" => draw_countermeasures(spot, s),
        "place" => draw_place(spot, s),
        "status" => draw_status(spot, s),
        "vitals" => draw_vitals(spot, s),
        "hangar" => draw_exec_hangar(spot, s),
        "server" => draw_server(spot, s),
        "stopwatch" => draw_stopwatch(spot, s),
        "note" => draw_note(spot, s),
        _ => {}
    }
}

/// (text, size) that fits in the widget's box: smaller if it has to be, and cut off if that isn't enough.
fn fitting(spot: &Spot, text: &str, mut size: f64) -> (String, f64) {
    let room = (spot.sw * layout::size_of(spot.item).1) as i32;
    let p = spot.p();
    while size > 12.0 && p.measure(text, size).0 > room {
        size -= 1.0;
    }
    let mut text: Vec<char> = text.chars().collect();
    while text.len() > 1 && p.measure(&text.iter().collect::<String>(), size).0 > room {
        text.pop();
    }
    (text.into_iter().collect(), size)
}

fn items(list: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    list.iter().map(|(t, s)| (t.to_string(), *s)).collect()
}

// ---- ship ----

fn draw_ship(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        let name: String = spot.tel().ship.clone().unwrap_or_default().chars().take(24).collect();
        let (name, size) = fitting(spot, &name, 28.0);
        spot.p().text(s, &name, (spot.x, spot.y), size, "info", "center", 0);
    }
}

/// Only what needs attention, big: lit caution lights, anything powered off, and low hydrogen.
fn draw_warnings(spot: &Spot, s: &mut Surface) {
    let (c, p, tel) = (spot.c, spot.p(), spot.tel());
    let sw = spot.sw;
    let (top, end) = (spot.top, spot.bottom);
    let full_top = sw * 0.26 + p.px(12.0) as f64;
    let full = sw * layout::area("middle").end - full_top;
    let at = |y: f64| top + (sw * y - full_top) * ((end - top) / full);
    if !spot.in_ship() {
        if !tel.live {
            p.text(s, &format!("NO TELEMETRY\n{}", c.game_status()), (spot.x, at(0.36)), 24.0, "dim", "center", 0);
        }
        return;
    }
    let lit: Vec<(String, &'static str)> = SHIP_ANNUN_ROWS
        .iter()
        .flat_map(|row| row.iter())
        .map(|n| (n.to_string(), caution_style(tel.annun.get(*n).map(|s| s.as_str()), n)))
        .filter(|x| LIT.contains(&x.1))
        .collect();
    let mut off: Vec<String> = tel.power.iter().filter(|(k, v)| !**v && *k != "GRAV").map(|(k, _)| k.clone()).collect();
    // the power map is sorted; keep the game's own order for what's off
    let order = crate::telemetry::POWER.iter().map(|(_, n)| *n).collect::<Vec<_>>();
    off.sort_by_key(|k| order.iter().position(|o| o == k).unwrap_or(99));
    if let Some(i) = off.iter().position(|k| k == "EMIT") {
        off.remove(i);
        if !off.iter().any(|k| k == "SHLD") {
            off.push("SHLD".into());
        }
    }
    if tel.nav {
        off.retain(|k| k != "SHLD");
    }
    let mut lit = lit;
    if tel.quantum || tel.gunner() {
        lit.retain(|x| x.0 != "THR");
        off.retain(|k| k != "THR");
    }
    let cautions: Vec<Vec<(String, &'static str)>> = lit.chunks(5).map(|c| c.to_vec()).collect();
    if tel.power.get("PWR") == Some(&false) {
        let y = draw_rows(spot, s, &cautions, &[], &[], p.px(38.0) as f64);
        p.text(
            s,
            "POWERED DOWN",
            (spot.x, if !lit.is_empty() { y + p.px(20.0) as f64 } else { at(0.37) }),
            30.0,
            "dim",
            "center",
            0,
        );
        return;
    }
    let assists = assist_warnings(spot);
    let doors = door_warnings(spot);
    let fuel: Vec<(String, &'static str)> = match spot.page.fuel_warning {
        Some(w) if !tel.gunner() => vec![("H-FUEL LOW".into(), w)],
        _ => vec![],
    };
    let damage = damage_warnings(tel);
    let status: Vec<(String, &'static str)> =
        if tel.power.get("THR") == Some(&true) && tel.ifcs.get("CPLD") == Some(&false) && !tel.gunner() {
            items(&[("DECOUPLED", "status")])
        } else {
            vec![]
        };
    if damage.is_empty()
        && lit.is_empty()
        && off.is_empty()
        && assists.is_empty()
        && fuel.is_empty()
        && doors.is_empty()
    {
        p.text(s, "SYSTEMS NORMAL", (spot.x, at(0.42)), 22.0, "info", "center", 0);
        if !status.is_empty() {
            word_row(c, s, &status, at(0.50).max(at(0.42) + p.px(36.0) as f64), 30.0, 0.62);
        }
        return;
    }
    let faults: Vec<Vec<(String, &'static str)>> = off
        .chunks(4)
        .enumerate()
        .map(|(i, chunk)| {
            let last = (i + 1) * 4 >= off.len();
            vec![(chunk.join(" ") + if last { " OFF" } else { "" }, "fault")]
        })
        .collect();
    let mut others = damage;
    others.extend(fuel);
    others.extend(doors);
    others.extend(status);
    others.extend(assists);
    draw_rows(spot, s, &cautions, &faults, &others, 0.0);
}

type Row = Vec<(String, &'static str)>;

/// Stack the warnings, using the first layout that fits. Returns the y just below them.
fn draw_rows(
    spot: &Spot,
    s: &mut Surface,
    cautions: &[Row],
    faults: &[Row],
    others: &[(String, &'static str)],
    keep: f64,
) -> f64 {
    let (c, p) = (spot.c, spot.p());
    let (top, end) = (spot.top, spot.bottom - keep);
    let few = cautions.len() == 1 && cautions[0].len() <= 3;
    let mut layouts: Vec<(f64, f64, f64)> = Vec::new();
    if few {
        layouts.push(FEW_CAUTIONS);
    }
    layouts.extend(ROW_LAYOUTS);
    let mut rows: Vec<(Row, f64)> = Vec::new();
    let mut heights: Vec<f64> = Vec::new();
    let mut gap = 0.0;
    let mut fits = false;
    for (big, small, g) in layouts {
        gap = g;
        rows = cautions.iter().map(|r| (r.clone(), big)).collect();
        rows.extend(faults.iter().cloned().chain(fit_rows(c, others, small, spot.sw * 0.68)).map(|r| (r, small)));
        heights = rows.iter().map(|(r, size)| row_height(c, r, *size)).collect();
        if top + heights.iter().sum::<f64>() + p.px(gap) as f64 * (rows.len() as f64 - 1.0) <= end {
            fits = true;
            break;
        }
    }
    if !fits {
        let more_h = p.measure("H", 20.0).1 as f64;
        let mut hidden = 0usize;
        let pg = p.px(gap) as f64;
        while !rows.is_empty()
            && top
                + heights.iter().sum::<f64>()
                + pg * (rows.len() as f64 - 1.0)
                + if hidden > 0 { pg + more_h } else { 0.0 }
                > end
        {
            let (row, _) = rows.pop().unwrap();
            heights.pop();
            hidden +=
                row.iter()
                    .map(|(t, style)| {
                        if *style == "fault" {
                            t.split_whitespace().count() - t.ends_with(" OFF") as usize
                        } else {
                            1
                        }
                    })
                    .sum::<usize>();
        }
        if hidden > 0 {
            rows.push((vec![(format!("+{hidden} MORE"), "alert")], 20.0));
            heights.push(more_h);
        }
    }
    let mut y = top;
    for ((row, size), h) in rows.iter().zip(heights) {
        word_row(c, s, row, y + h / 2.0, *size, 0.62);
        y += h + p.px(gap) as f64;
    }
    y
}

/// A badly damaged hull, and any shield face that's down. In NAV the game turns the shields off, so that isn't news.
fn damage_warnings(tel: &ShipData) -> Row {
    let mut out = vec![];
    if let Some(hull) = tel.hull.filter(|h| *h < HULL_LOW) {
        let style = if hull < HULL_VERY_LOW { "major" } else { "minor" };
        out.push((format!("HULL {}%", util::pyround(hull * 100.0)), style));
    }
    if !tel.nav && !tel.quantum && tel.power.get("SHLD") == Some(&true) {
        let down = |v: &f64| *v < 0.01;
        if !tel.shield_faces.is_empty() && tel.shield_faces.iter().all(down) {
            out.push(("SHIELDS DOWN".into(), "major"));
        } else {
            let names = ["FRONT", "BACK", "LEFT", "RIGHT"].iter().zip(&tel.shield_faces);
            out.extend(names.filter(|(_, v)| down(v)).map(|(n, _)| (format!("{n} SHLD DOWN"), "major")));
        }
    }
    out
}

/// A door that's open (a caution), or doors that are unlocked (softer).
fn door_warnings(spot: &Spot) -> Row {
    let tel = spot.tel();
    if spot.item["doors"] == Json::Bool(false) || tel.gunner() {
        return vec![];
    }
    if tel.doors_open == Some(true) {
        return items(&[("DOORS OPEN", "minor")]);
    }
    if tel.doors_locked == Some(false) {
        return items(&[("DOORS UNLOCKED", "soft_warn")]);
    }
    vec![]
}

/// Flight assists that differ from your usual settings (amber).
fn assist_warnings(spot: &Spot) -> Row {
    let tel = spot.tel();
    if tel.power.get("THR") != Some(&true) || tel.ifcs.is_empty() || tel.quantum || tel.taken_over || tel.gunner() {
        return vec![];
    }
    let own = &spot.item["assists"];
    let usual = if util::truthy(own) { own } else { &spot.c.cfg["ship_page"]["assist_defaults"] };
    let mut out = vec![];
    if let Some(map) = usual.as_object() {
        for (name, want) in map {
            if let Some(cur) = tel.ifcs.get(name) {
                if *cur != util::truthy(want) {
                    out.push((format!("{name} {}", if *cur { "ON" } else { "OFF" }), "minor"));
                }
            }
        }
    }
    out
}

fn draw_cautions(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        let tel = spot.tel();
        for (r, row) in SYS_ANNUN_ROWS.iter().enumerate() {
            let it: Row =
                row.iter().map(|n| (n.to_string(), caution_style(tel.annun.get(*n).map(|s| s.as_str()), n))).collect();
            word_row(spot.c, s, &it, spot.top + spot.u * (0.0265 + 0.057 * r as f64), 22.0, 0.62 * spot.k);
        }
    }
}

fn draw_power(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        let tel = spot.tel();
        for (r, row) in POWER_ROWS.iter().enumerate() {
            let it: Row = row.iter().map(|n| (n.to_string(), power_style(tel, n))).collect();
            word_row(spot.c, s, &it, spot.top + spot.u * (0.024 + 0.052 * r as f64), 20.0, 0.62 * spot.k);
        }
    }
}

fn draw_modes(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        let tel = spot.tel();
        let it: Row = IFCS_ROW
            .iter()
            .map(|n| (n.to_string(), if tel.ifcs.get(*n).copied().unwrap_or(false) { "on" } else { "off" }))
            .collect();
        word_row(spot.c, s, &it, spot.y, 20.0, 0.62 * spot.k);
    }
}

/// None for anything that can't be shown. The game can send impossible numbers when it has no reading.
pub fn number(v: Option<f64>, most: f64) -> Option<f64> {
    v.filter(|v| v.is_finite() && v.abs() < most)
}

/// Named values in a row: small names in grey, big numbers in white. Each has its own place, whatever it says.
fn values(spot: &Spot, s: &mut Surface, y: f64, list: &[(&str, String, &str)], size: f64, width: f64) {
    let p = spot.p();
    let (small, gap) = (size * 0.62, p.px(size * 0.28) as f64);
    let each = spot.u * width / list.len() as f64;
    let shift = |size: f64| p.cap_shift(p.px(size)) as f64;
    // the names stand on the same line as the numbers
    let base = (p.px(size) - p.px(small)) as f64 * 0.355;
    let usual = p.measure(USUAL, size).0 as f64;
    for (i, (name, value, color)) in list.iter().enumerate() {
        let middle = spot.x - spot.u * width / 2.0 + each * (i as f64 + 0.5);
        let name_w = p.measure(name, small).0 as f64;
        let x = middle - (name_w + gap + usual.max(p.measure(value, size).0 as f64)) / 2.0;
        p.text(s, name, (x, y + base - shift(small)), small, "info", "midleft", 0);
        p.text(s, value, (x + name_w + gap, y - shift(size)), size, *color, "midleft", 0);
    }
}

fn signed(v: Option<f64>) -> String {
    match v.map(util::pyround) {
        None => "--".into(),
        Some(v) if v != 0.0 => format!("{:+}", v as i64),
        _ => "0".into(),
    }
}

fn draw_flight(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    let parts = layout::parts_of(spot.item);
    let list: Vec<(&str, String, &str)> = parts
        .iter()
        .map(|part| match *part {
            "speed" => {
                ("SPD", number(tel.speed, 99999.0).map(|v| format!("{v:.0}")).unwrap_or_else(|| "--".into()), "fg")
            }
            "vsi" => ("V/S", signed(number(tel.vsi, 99999.0)), "fg"),
            _ => {
                let g = number(tel.g.map(|g| g.0), 99.9);
                ("G", g.map(|v| format!("{v:.1}")).unwrap_or_else(|| "--".into()), "fg")
            }
        })
        .collect();
    values(spot, s, spot.y, &list, 36.0, 0.20 * list.len() as f64);
}

/// Your heading in a box, over a scale that moves as you turn.
fn draw_heading(spot: &Spot, s: &mut Surface) {
    let Some(heading) = number(spot.tel().heading, 1e6).filter(|_| spot.in_ship()) else { return };
    let (p, u, x) = (spot.p(), spot.u, spot.x);
    let (half, each) = (u * 0.26, u * 0.26 / 45.0);
    let line = util::pyround(spot.top + u * 0.050);
    let clip = s.clip;
    s.set_clip(Some(
        Rect::new(rnd(x - u * 0.28), rnd(spot.top), rnd(u * 0.56), (spot.bottom - spot.top).ceil() as i32).clip(&clip),
    ));
    let first = ((heading - 45.0) / 5.0).ceil() as i64 * 5;
    let last = ((heading + 45.0) / 5.0).floor() as i64 * 5;
    let mut d = first;
    while d <= last {
        let tx = x + (d as f64 - heading) * each;
        let major = d.rem_euclid(10) == 0;
        p.line(
            s,
            (tx, line),
            (tx, line + u * if major { 0.016 } else { 0.009 }),
            if major { p.color("info") } else { p.faint() },
            2.0,
        );
        if d.rem_euclid(30) == 0 {
            let text = match d.rem_euclid(360) {
                0 => "N".to_string(),
                90 => "E".into(),
                180 => "S".into(),
                270 => "W".into(),
                v => format!("{:02}", v / 10),
            };
            p.text(s, &text, (tx, line + u * 0.032), 18.0, "info", "center", 0);
        }
        d += 5;
    }
    s.set_clip(Some(clip));
    p.line(s, (x - half, line), (x + half, line), p.faint(), 1.0);
    p.lines(
        s,
        &[(x - u * 0.009, line - u * 0.008), (x, line), (x + u * 0.009, line - u * 0.008)],
        "accent",
        3.0,
        false,
    );
    let shown = (util::pyround(heading) as i64).rem_euclid(360);
    p.text(
        s,
        &format!("{shown:03}"),
        (x, spot.top + u * 0.0185 - p.cap_shift(p.px(28.0)) as f64),
        28.0,
        "fg",
        "center",
        BOX,
    );
}

/// A name, a bar and a percentage. It turns amber when low, and red when very low.
fn draw_bar(spot: &Spot, s: &mut Surface, y: f64, name: &str, value: Option<f64>) {
    let color = number(value, 1e6).map(level_color).unwrap_or("dim");
    draw_level(spot, s, y, name, value, color);
}

fn draw_level(spot: &Spot, s: &mut Surface, y: f64, name: &str, value: Option<f64>, color: &str) {
    let (p, u, x) = (spot.p(), spot.u, spot.x);
    let shift = |size: f64| p.cap_shift(p.px(size)) as f64;
    p.text(s, name, (x - u * 0.29, y - shift(18.0)), 18.0, "info", "midleft", 0);
    level_bar(p, s, (x - u * 0.13, x + u * 0.18), y, value, color);
    let text = number(value, 1e6).map(|v| format!("{}%", util::pyround(v.clamp(0.0, 1.0) * 100.0)));
    let look = if text.is_none() { "dim" } else { color };
    p.text(s, text.as_deref().unwrap_or("--"), (x + u * 0.29, y - shift(26.0)), 26.0, look, "midright", 0);
}

/// A thin track with a solid bar on it, cut at each quarter so it can be read at a glance.
pub fn level_bar(p: &Painter, s: &mut Surface, (x0, x1): (f64, f64), y: f64, value: Option<f64>, color: &str) {
    let h = p.px(10.0);
    let track = Rect::new(rnd(x0), 0, rnd(x1 - x0), p.px(2.0)).anchored("midleft", (rnd(x0), rnd(y)));
    s.fill(p.faint(), track);
    let Some(value) = number(value, 1e6).map(|v| v.clamp(0.0, 1.0)) else { return };
    let bar = Rect::new(0, 0, rnd((x1 - x0) * value), h).anchored("midleft", (rnd(x0), rnd(y)));
    s.fill(p.color(if color == "fg" { "accent" } else { color }), bar);
    for quarter in 1..4 {
        let at = rnd(x0 + (x1 - x0) * quarter as f64 / 4.0);
        // not where it would leave a sliver
        if at + p.px(6.0) < bar.right() {
            s.fill((0, 0, 0), Rect::new(0, 0, p.px(3.0), h).anchored("center", (at, rnd(y))));
        }
    }
}

fn draw_fuel(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        draw_bar(spot, s, spot.y, "HYDROGEN", spot.tel().h2);
    }
}

fn draw_boost(spot: &Spot, s: &mut Surface) {
    if spot.in_ship() {
        draw_bar(spot, s, spot.y, "BOOST", spot.tel().boost.and_then(|b| b.1));
    }
}

// ---- flight and combat ----

/// Quantum fuel, then the quantum drive's caution light beside JUMP (lit during travel).
fn draw_quantum(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    draw_bar(spot, s, spot.top + spot.u * 0.023, "QT FUEL", tel.qt);
    let light = caution_style(tel.annun.get("QTM").map(|s| s.as_str()), "QTM");
    let it: Row = vec![("QDRV".to_string(), light), ("JUMP".to_string(), if tel.quantum { "on" } else { "nominal" })];
    word_row(spot.c, s, &it, spot.top + spot.u * 0.068, 20.0, 0.40 * spot.k);
}

/// Gear, VTOL and LANDED on one row, radar altitude and vertical speed on the next.
fn draw_landing(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    let moving = |part: &str| matches!(tel.part(part).map(|s| s.as_str()), Some("DEPLOYING") | Some("RETRACTING"));
    let part_style = |part: &str| match tel.part(part).map(|s| s.as_str()) {
        Some("DEPLOYED") => "on",
        Some("DEPLOYING") | Some("RETRACTING") => "soft_warn",
        Some(_) => "nominal",
        None => "off",
    };
    let gear = match tel.gear.as_deref() {
        Some("DEPLOYED") => "GEAR DN",
        Some("RETRACTED") => "GEAR UP",
        Some(_) if moving("gear") => "GEAR ...",
        _ => "GEAR",
    };
    let mut top: Row = vec![(gear.to_string(), part_style("gear"))];
    if tel.vtol.is_some() {
        top.push(("VTOL".to_string(), part_style("vtol")));
    }
    top.push(("LANDED".to_string(), if tel.landed == Some(true) { "on" } else { "nominal" }));
    word_row(spot.c, s, &top, spot.top + spot.u * 0.024, 20.0, 0.60 * spot.k);
    let ralt = number(tel.radar_alt, 99999.0).filter(|v| *v >= 0.0);
    let vsi = number(tel.vsi, 99999.0);
    let sinking = vsi.is_some_and(|v| v <= -10.0) && ralt.is_some_and(|a| a < 50.0);
    let list = [
        ("RALT", ralt.map(|v| format!("{v:.0}")).unwrap_or_else(|| "--".into()), "fg"),
        ("V/S", signed(vsi), if sinking { "alert" } else { "fg" }),
    ];
    values(spot, s, spot.top + spot.u * 0.070, &list, 28.0, 0.42);
}

/// The fire preset's name, then how many weapons are ready, the gimbals and staggered fire.
fn draw_weapons(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    let preset = tel.weapon_preset.clone().unwrap_or_default().to_uppercase();
    if !preset.is_empty() {
        let (text, size) = fitting(spot, &preset, 22.0);
        spot.p().text(s, &text, (spot.x, spot.top + spot.u * 0.022), size, "info", "center", 0);
    }
    let mut it: Row = Vec::new();
    if !tel.weapons.is_empty() {
        let ready = tel.weapons.iter().filter(|w| w.ready).count();
        let style = if ready == tel.weapons.len() {
            "on"
        } else if ready == 0 {
            "alert"
        } else {
            "soft_warn"
        };
        it.push((format!("READY {ready}/{}", tel.weapons.len()), style));
    }
    if let Some(locked) = tel.gimbals_locked {
        it.push((if locked { "GMBL LOCK" } else { "GMBL" }.to_string(), if locked { "on" } else { "nominal" }));
    }
    if let Some(stagger) = tel.staggered_fire {
        it.push(("STAGGER".to_string(), if stagger { "on" } else { "nominal" }));
    }
    if it.is_empty() && preset.is_empty() {
        spot.p().text(s, "NO WEAPONS DATA", (spot.x, spot.y), 18.0, "dim", "center", 0);
        return;
    }
    word_row(spot.c, s, &it, spot.top + spot.u * 0.066, 20.0, 0.64 * spot.k);
}

/// How a count of countermeasures looks: fine, few (amber) or none (red).
fn left_style(n: u32) -> &'static str {
    match n {
        0 => "alert",
        1..=3 => "soft_warn",
        _ => "plain",
    }
}

fn draw_countermeasures(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    let left = |name: &'static str, n: Option<u32>| {
        let color = match n.map(left_style) {
            Some("alert") => "alert",
            Some("soft_warn") => "warn",
            Some(_) => "fg",
            None => "dim",
        };
        (name, n.map(|n| n.to_string()).unwrap_or_else(|| "--".into()), color)
    };
    values(spot, s, spot.y, &[left("DECOY", tel.decoys), left("NOISE", tel.noise)], 30.0, 0.46);
}

/// How a level from 0 to 1 looks: fine, low (amber) or very low (red). The same as draw_bar's.
fn level_color(v: f64) -> &'static str {
    if v > 0.3 {
        "fg"
    } else if v > 0.15 {
        "warn"
    } else {
        "alert"
    }
}

/// Part of a circle, in degrees clockwise from the top.
fn arc(p: &Painter, s: &mut Surface, at: (f64, f64), r: f64, from: f64, to: f64, color: Rgb, w: f64) {
    let steps = ((to - from).abs() / 4.0).ceil().max(1.0) as usize;
    let points: Vec<(f64, f64)> = (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f64 / steps as f64).to_radians();
            (at.0 + r * a.sin(), at.1 - r * a.cos())
        })
        .collect();
    p.lines(s, &points, color, w, false);
}

/// The hull's color goes with its warning.
fn hull_color(v: f64) -> &'static str {
    match v {
        v if v < HULL_VERY_LOW => "alert",
        v if v < HULL_LOW => "warn",
        _ => "fg",
    }
}

/// The ship from above, half of it: (across, along) from its middle, nose first.
const SHIP_SHAPE: [(f64, f64); 9] = [
    (0.0, -1.0),
    (0.14, -0.62),
    (0.20, -0.18),
    (0.86, 0.34),
    (0.86, 0.56),
    (0.30, 0.46),
    (0.36, 0.80),
    (0.14, 0.74),
    (0.0, 0.62),
];

/// The hull as a ship from above, inside its shield: a ring in as many parts as the ship has faces. Each part shrinks
/// towards its middle as that face drains.
fn draw_shields(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let (p, u, tel) = (spot.p(), spot.u, spot.tel());
    let at = (spot.x, spot.top + u * 0.084);
    let hull = tel.hull.map(hull_color).unwrap_or("dim");
    let scale = u * 0.046;
    let right = SHIP_SHAPE.iter().map(|(x, y)| (at.0 + x * scale, at.1 + y * scale));
    let left = SHIP_SHAPE.iter().rev().map(|(x, y)| (at.0 - x * scale, at.1 + y * scale));
    let outline: Vec<(f64, f64)> = right.chain(left).collect();
    p.lines(s, &outline, hull, 2.0, true);
    // (middle, half its width) of each face, in the game's order: front, back, left, right
    let faces: &[(f64, f64)] = match tel.shield_faces.len() {
        0 => &[],
        1 => &[(0.0, 180.0)],
        2 => &[(0.0, 84.0), (180.0, 84.0)],
        _ => &[(0.0, 39.0), (180.0, 39.0), (270.0, 39.0), (90.0, 39.0)],
    };
    let r = u * 0.073;
    for ((middle, half), level) in faces.iter().zip(&tel.shield_faces) {
        let gone = *level < 0.01;
        arc(p, s, at, r, middle - half, middle + half, if gone { p.color("alert") } else { p.faint() }, 2.0);
        if !gone {
            let color = match level_color(*level) {
                "fg" => "accent",
                low => low,
            };
            arc(p, s, at, r, middle - half * level, middle + half * level, p.color(color), 6.0);
        }
    }
    let label = |s: &mut Surface, side: f64, name: &str, v: Option<f64>, color: &str| {
        let x = spot.x + side * u * 0.220;
        let shift = |size: f64| p.cap_shift(p.px(size)) as f64;
        p.text(s, name, (x, at.1 - u * 0.040 - shift(20.0)), 20.0, "info", "center", 0);
        let text = v.map(|v| format!("{}%", util::pyround(v * 100.0))).unwrap_or_else(|| "--".into());
        p.text(s, &text, (x, at.1 + u * 0.016 - shift(48.0)), 48.0, color, "center", 0);
    };
    label(s, -1.0, "SHIELD", tel.shield, tel.shield.map(level_color).unwrap_or("dim"));
    label(s, 1.0, "HULL", tel.hull, hull);
}

// ---- where the ship is going ----

/// NAV and SCM (stealth only while it's on), blinking until the ship has finished changing, then your seat's own mode.
fn draw_mode(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let tel = spot.tel();
    let look = |name: &str| match tel.master_mode {
        Some((mode, ready)) if mode == name => {
            if ready {
                "on"
            } else {
                "minor_flash"
            }
        }
        Some(_) => "nominal",
        None => "off",
    };
    let mut it: Row = items(&[("NAV", look("NAV")), ("SCM", look("SCM"))]);
    if tel.master_mode.is_some_and(|m| m.0 == "STEALTH") {
        it.push(("STEALTH".into(), look("STEALTH")));
    }
    if let Some(seat) = &tel.operator_mode {
        it.push((seat.replace("QUANTUM NAVIGATION", "QUANTUM"), "status"));
    }
    word_row(spot.c, s, &it, spot.y, 20.0, 0.60 * spot.k);
}

/// A distance as the game's HUD has it: M, KM, MM (thousands of km) or GM (millions of km).
pub fn distance(metres: f64) -> String {
    let (v, unit) = match metres.abs() {
        m if m >= 999.5e6 => (metres / 1e9, "GM"),
        m if m >= 999.5e3 => (metres / 1e6, "MM"),
        m if m >= 999.5 => (metres / 1e3, "KM"),
        _ => return format!("{metres:.0} M"),
    };
    if v.abs() < 99.95 {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.0} {unit}")
    }
}

/// How long something takes: 3:24, 1:02:09 from an hour, 2D 4H from a day.
pub fn duration(seconds: f64) -> String {
    let t = seconds.max(0.0) as i64;
    let (d, h, m, s) = (t / 86400, t / 3600 % 24, t / 60 % 60, t % 60);
    match (d, h) {
        (0, 0) => format!("{m}:{s:02}"),
        (0, _) => format!("{h}:{m:02}:{s:02}"),
        _ => format!("{d}D {h}H"),
    }
}

fn draw_jump(spot: &Spot, s: &mut Surface) {
    if !spot.in_ship() {
        return;
    }
    let (p, tel) = (spot.p(), spot.tel());
    let row = |n: f64| spot.top + spot.u * (0.024 + 0.035 * n);
    let state = tel.jump.as_ref().map(|j| j.state.as_str()).unwrap_or("");
    let (title, look) = match state {
        "ALIGNING" => ("QUANTUM SPOOLING", "minor"),
        "TRAVELING" => ("QUANTUM TRAVEL", "on"),
        "COOLDOWN" => ("QUANTUM COOLING", "soft_warn"),
        "IDLE" => ("QUANTUM READY", "nominal"),
        "OFF" => ("QUANTUM DRIVE OFF", "off"),
        _ => ("NO QUANTUM DRIVE", "off"),
    };
    word_row(spot.c, s, &items(&[(title, look)]), row(0.0), 20.0, 0.60 * spot.k);
    let Some(j) = &tel.jump else { return };
    let middle = |s: &mut Surface, text: &str, n: f64, size: f64, color: &str| {
        let (text, size) = fitting(spot, text, size);
        p.text(s, &text, (spot.x, row(n) - p.cap_shift(p.px(size)) as f64), size, color, "center", 0);
    };
    match state {
        "ALIGNING" => {
            draw_level(spot, s, row(1.15), "SPOOL", Some(j.spool), "fg");
            draw_level(spot, s, row(2.15), "CALIBRATE", Some(j.calibration), "fg");
        }
        "TRAVELING" => {
            middle(s, tel.wp_name.as_deref().unwrap_or("UNKNOWN DESTINATION"), 1.12, 28.0, "fg");
            let mut left = vec![];
            left.extend(tel.wp_range.map(|km| ("DIST", distance(km * 1000.0), "fg")));
            left.extend(j.eta.map(|t| ("ETA", duration(t), "fg")));
            if !left.is_empty() {
                values(spot, s, row(2.2), &left, 26.0, 0.27 * left.len() as f64);
            }
        }
        "OFF" => {}
        _ => draw_bar(spot, s, row(1.4), "QT FUEL", tel.qt),
    }
}

// ---- you ----

/// Text on at most `most` lines no wider than `room`, cut short with an ellipsis if it's longer.
fn wrapped(p: &Painter, text: &str, size: f64, room: f64, most: usize) -> Vec<String> {
    let fits = |t: &str| p.measure(t, size).0 as f64 <= room;
    let mut lines: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let longer = lines.last().map(|l| format!("{l} {word}")).filter(|l| fits(l));
        if let Some(longer) = longer {
            *lines.last_mut().unwrap() = longer;
        } else if lines.len() < most {
            lines.push(word.to_string());
        } else {
            let mut last = lines.pop().unwrap_or_default();
            while !last.is_empty() && !fits(&format!("{last}...")) {
                last.pop();
            }
            lines.push(format!("{}...", last.trim_end()));
            return lines;
        }
        // a word that's too long by itself
        while lines.last().is_some_and(|l| l.chars().count() > 1 && !fits(l)) {
            lines.last_mut().unwrap().pop();
        }
    }
    lines
}

/// The tracked contract: its title, what to do next, then a mark for each objective and the time left.
fn draw_contract(spot: &Spot, s: &mut Surface) {
    let (p, u) = (spot.p(), spot.u);
    if !spot.tel().live {
        return;
    }
    let Some(k) = spot.tel().contract.as_ref().filter(|k| !k.title.is_empty()) else {
        p.text(s, "NO CONTRACT TRACKED", (spot.x, spot.y), 20.0, "dim", "center", 0);
        return;
    };
    let (title, size) = fitting(spot, &k.title.to_uppercase(), 22.0);
    p.text(s, &title, (spot.x, spot.top + u * 0.016), size, "info", "center", 0);
    let room = spot.sw * layout::size_of(spot.item).1;
    let what = if k.objective.is_empty() { "NO ACTIVE OBJECTIVE".into() } else { k.objective.to_uppercase() };
    let lines = wrapped(p, &what, 20.0, room, 2);
    for (i, line) in lines.iter().enumerate() {
        let y = spot.top + u * (if lines.len() == 1 { 0.059 } else { 0.047 + 0.026 * i as f64 });
        p.text(s, line, (spot.x, y), 20.0, if k.objective.is_empty() { "dim" } else { "fg" }, "center", 0);
    }
    // the marks (or just the count, if there are too many), then the time left
    let y = spot.top + u * 0.108;
    let count = format!("{}/{}", k.done, k.total);
    let time = k.ends_at.map(|t| t - util::now());
    let time_text = time.map(|t| if t > 0.0 { format!("{} LEFT", duration(t)) } else { "EXPIRED".into() });
    let (w, gap, space) = (u * 0.022, u * 0.008, u * 0.016);
    let marks = if (1..=10).contains(&k.total) { k.total } else { 0 };
    let marks_w = if marks > 0 { marks as f64 * (w + gap) + gap } else { 0.0 };
    let wide = |t: &str| p.measure(t, 20.0).0 as f64;
    let total = marks_w + wide(&count) + time_text.as_ref().map(|t| space * 2.0 + wide(t)).unwrap_or(0.0);
    let mut x = spot.x - total / 2.0;
    for i in 0..marks {
        let r = Rect::new(rnd(x), rnd(y - u * 0.008), rnd(w), rnd(u * 0.016));
        let done = i < k.done;
        p.tile(s, r, if done { "fg" } else { "dim" }, if done { 0 } else { 2 }, 3.0);
        x += w + gap;
    }
    x += if marks > 0 { gap } else { 0.0 };
    let shift = p.cap_shift(p.px(20.0)) as f64;
    p.text(s, &count, (x, y - shift), 20.0, "info", "midleft", 0);
    if let (Some(text), Some(left)) = (time_text, time) {
        let color = match left {
            t if t < 120.0 => "alert",
            t if t < 600.0 => "warn",
            _ => "info",
        };
        p.text(s, &text, (x + wide(&count) + space * 2.0, y - shift), 20.0, color, "midleft", 0);
    }
}

fn draw_body(spot: &Spot, s: &mut Surface) {
    let tel = spot.tel();
    if !tel.live {
        return;
    }
    let row = |n: f64| spot.top + spot.u * 0.046 * (n + 0.5);
    draw_bar(spot, s, row(0.0), "WATER", tel.water);
    draw_bar(spot, s, row(1.0), "FOOD", tel.food);
    let mut it: Row = vec![(
        format!("HR {}", tel.heart_rate.map(|v| format!("{v:.0}")).unwrap_or_else(|| "--".into())),
        if tel.heart_rate.is_some_and(|v| v > 150.0) { "soft_warn" } else { "plain" },
    )];
    if let Some(t) = number(tel.body_temp, 1000.0) {
        it.push((format!("{t:.1}\u{b0}C"), if (35.0..=39.0).contains(&t) { "plain" } else { "soft_warn" }));
    }
    // the game doesn't give its unit, so there's no level at which it's called dangerous
    if let Some(r) = number(tel.radiation, 1e6).filter(|r| *r > 0.0) {
        it.push((format!("RAD {r:.1}"), "soft_warn"));
    }
    word_row(spot.c, s, &it, row(2.0), 22.0, 0.56 * spot.k);
}

fn draw_vitals(spot: &Spot, s: &mut Surface) {
    if spot.tel().live {
        for (r, part) in layout::parts_of(spot.item).into_iter().enumerate() {
            let v = if part == "health" { spot.tel().health } else { spot.tel().oxygen };
            draw_bar(spot, s, spot.top + spot.u * 0.046 * (r as f64 + 0.5), &part.to_uppercase(), v);
        }
    }
}

// ---- place ----

/// The place and what it's part of: NEW BABBAGE · MICROTECH.
fn draw_where(spot: &Spot, s: &mut Surface) {
    if !spot.tel().live {
        return;
    }
    let place = &spot.tel().place;
    let text = place.iter().rev().take(2).cloned().collect::<Vec<_>>().join(" \u{b7} ");
    let (text, size) = fitting(spot, if text.is_empty() { "UNKNOWN LOCATION" } else { &text }, 24.0);
    let color = if place.is_empty() { "dim" } else { "info" };
    caps_text(spot.c, s, &text, (spot.x, spot.y), size, color, "center");
}

fn log_ok(spot: &Spot) -> bool {
    spot.gl.is_some() && spot.c.gamelog_path().is_some()
}

/// Star Citizen is running and hasn't closed. Otherwise Game.log is the last session's.
fn game_on(spot: &Spot) -> bool {
    log_ok(spot) && spot.c.gamelog_running() && !spot.gl.map(|g| g.quit).unwrap_or(true)
}

/// Who's in charge here (from telemetry since 5.0, or Game.log), then tiles for your CrimeStat and LANDED.
fn draw_place(spot: &Spot, s: &mut Surface) {
    let (c, p, tel, sw) = (spot.c, spot.p(), spot.tel(), spot.sw);
    let (size, pad) = (22.0, p.px(14.0) as f64);
    let told = tel.live && tel.armistice.is_some(); // the game says where you are, so nowhere is an answer too
    let (place, color): (String, &str) = if !told && !log_ok(spot) {
        ("GAME.LOG NOT FOUND".into(), "dim")
    } else {
        let logged = || spot.gl.and_then(|g| g.jurisdiction.clone()).filter(|j| game_on(spot) && !j.is_empty());
        match if told { tel.jurisdiction.clone() } else { logged() } {
            Some(j) => {
                let lawless = j.contains("UNGOVERNED") || j.contains("LAWLESS");
                (j.chars().take(26).collect(), if lawless { "warn" } else { "info" })
            }
            None => (String::new(), "info"),
        }
    };
    let gap = p.px(16.0) as f64;
    let mut tiles: Vec<(String, &str, f64)> = vec![];
    if let Some(n) = tel.crime.filter(|n| tel.live && *n > 0) {
        tiles.push((format!("CS {n}"), "alert", 0.0));
    }
    if tel.live && tel.landed == Some(true) {
        tiles.push(("LANDED".into(), "info", 0.0));
    }
    for t in &mut tiles {
        t.2 = p.measure(&t.0, size).0 as f64 + pad;
    }
    let tiles_w: f64 = tiles.iter().map(|t| t.2 + gap).sum();
    let extra = if place.is_empty() { (tiles_w - gap).max(0.0) } else { tiles_w };
    let mut place_size = 26.0;
    while place_size > 16.0 && p.measure(&place, place_size).0 as f64 + extra > spot.widest {
        place_size -= 1.0;
    }
    let place_w = p.measure(&place, place_size).0 as f64;
    let (x, y) = ((sw - place_w - extra) / 2.0, spot.y);
    if !place.is_empty() {
        caps_text(c, s, &place, (x, y), place_size, color, "midleft");
    }
    let mut tx = x + place_w + if place.is_empty() { 0.0 } else { gap };
    for (text, color, w) in &tiles {
        status_tile(c, s, text, color, tx + w / 2.0, y, *w, p.px(34.0), size);
        tx += w + gap;
    }
}

/// What applies here: zones (armistice from telemetry since 5.0, the rest from Game.log), and air and temperature (from telemetry).
fn draw_status(spot: &Spot, s: &mut Surface) {
    let (c, p, tel, sw) = (spot.c, spot.p(), spot.tel(), spot.sw);
    let (size, pad, gap) = (22.0, p.px(14.0) as f64, p.px(8.0) as f64);
    let show = layout::parts_of(spot.item);
    let mut spots: Vec<(&str, (&str, &str, bool))> = vec![];
    let logged = spot.gl.filter(|_| game_on(spot));
    if let Some(on) = tel.armistice.filter(|_| tel.live).or(logged.map(|g| g.armistice == Some(true))) {
        spots.push(("armistice", ("ARMISTICE", "info", on)));
    }
    if let Some(gl) = logged {
        spots.push(("monitored", ("MONITORED", "info", gl.monitored == Some(true))));
    }
    if let Some(b) = tel.breathable.filter(|_| tel.live) {
        spots.push(("air", if b { ("BREATHABLE", "info", true) } else { ("NO AIR", "alert", true) }));
    }
    let w = p.measure("BREATHABLE", size).0 as f64 + pad;
    let temp_w = p.measure("-100°C", size).0 as f64 + p.px(4.0) as f64;
    let tiles: Vec<&str> = show.iter().copied().filter(|x| *x != "temperature").collect();
    let has_temp = show.contains(&"temperature");
    let total = tiles.len() as f64 * w + if has_temp { temp_w } else { 0.0 } + (show.len() as f64 - 1.0) * gap;
    let (mut x, y) = ((sw - total) / 2.0, spot.y);
    for part in tiles {
        if let Some((_, (text, color, on))) = spots.iter().find(|(k, _)| *k == part) {
            if *on {
                status_tile(c, s, text, color, x + w / 2.0, y, w, p.px(34.0), size);
            } else {
                caps_text(c, s, text, (x + w / 2.0, y), size, "dim", "center");
            }
        }
        x += w + gap;
    }
    if let Some(t) = tel.ext_temp.filter(|t| has_temp && tel.live && t.abs() < 1000.0) {
        let temp = util::pyround(t);
        caps_text(c, s, &format!("{}°C", temp as i64), (x + temp_w / 2.0, y), size, temp_color(p, temp), "center");
    }
}

// ---- timers and notes ----

fn draw_exec_hangar(spot: &Spot, s: &mut Surface) {
    let Some(hg) = &spot.c.hangar else { return };
    let st = hg.state(util::now());
    let closing = match spot.item["minutes"].as_f64() {
        None => hangar_closing(spot.c, &st),
        Some(m) => hangar::closing_soon(&st, m),
    };
    let lights = spot.item["lights"].as_bool().unwrap_or(true);
    let times = hangar_times(spot, hg, &st, closing);
    let row = vec![
        ("EXEC HANGAR".to_string(), "off"),
        if st.online { ("ONLINE".to_string(), "plain") } else { ("OFFLINE".to_string(), "soft_alert") },
        (hangar::format_countdown(st.remaining_s), if closing { "soft_warn" } else { "off" }),
    ];
    let y = if lights || !times.is_empty() { spot.top + spot.u * 0.022 } else { spot.y };
    word_row(spot.c, s, &row, y, 24.0, 0.62 * spot.k);
    if !times.is_empty() {
        hangar_line(spot, s, if lights { Some(&st.lights) } else { None }, &times);
    } else if lights {
        draw_hangar_lights(
            spot.c,
            s,
            &st.lights,
            spot.top + spot.u * 0.055,
            spot.u * 0.05,
            spot.u * 0.02,
            spot.u * 0.014,
        );
    }
}

/// The words for the hangar's second line: [(text, how it's drawn), ...], or [] for none.
fn hangar_times(spot: &Spot, hg: &HangarStatus, st: &HState, closing: bool) -> Vec<(String, &'static str)> {
    let choice = spot.item["times"].as_str().unwrap_or("window");
    if choice == "none" {
        return vec![];
    }
    let style = spot.c.clock_style();
    let (open_s, shut_s) = hg.lengths();
    let change = st.next_change;
    if st.online {
        let mut parts = vec![
            ("CLOSES".to_string(), "label"),
            (hangar::clock(change, style, true), if closing { "amber" } else { "time" }),
        ];
        if choice == "window" {
            parts.push(("NEXT".into(), "label"));
            parts.push((hangar::clock(change + shut_s, style, true), "time"));
        }
        return parts;
    }
    if choice == "window" {
        return vec![("OPEN".into(), "label"), (hangar::window(change, change + open_s, style), "time")];
    }
    vec![("OPENS".into(), "label"), (hangar::clock(change, style, true), "time")]
}

fn hangar_look(look: &str) -> (&'static str, f64) {
    match look {
        "label" => ("dim", 1.0),
        "time" => ("info", 0.72),
        _ => ("warn", 0.85),
    }
}

/// The hangar's second line: its five lights (if they're on), then the clock times, centred together.
fn hangar_line(spot: &Spot, s: &mut Surface, lights: Option<&Vec<&'static str>>, parts: &[(String, &'static str)]) {
    let (c, p, u) = (spot.c, spot.p(), spot.u);
    let (h, space) = (u * 0.02, p.px(10.0) as f64);
    let room = spot.sw * layout::kind("hangar").map(|k| k.width).unwrap_or(0.62) * spot.k;
    let fit = |w: f64, gap: f64, after: f64, smallest: i32| -> (bool, (f64, f64, f64, f64, f64)) {
        let lights_w = if lights.is_some() { 5.0 * w + 4.0 * gap + after } else { 0.0 };
        let mut size = 20;
        loop {
            let text_w = parts.iter().map(|(t, _)| p.measure(t, size as f64).0 as f64).sum::<f64>()
                + space * (parts.len() as f64 - 1.0);
            if lights_w + text_w <= room || size == smallest {
                return (lights_w + text_w <= room, (w, gap, lights_w, size as f64, text_w));
            }
            size -= 1;
        }
    };
    let (fits, mut best) = fit(u * 0.038, u * 0.012, u * 0.03, 18);
    if !fits {
        best = fit(u * 0.029, u * 0.009, u * 0.022, 14).1;
    }
    let (w, gap, lights_w, size, text_w) = best;
    let mut x = spot.x - (lights_w + text_w) / 2.0;
    let top = spot.top + u * 0.055;
    if let Some(lights) = lights {
        for (i, light) in lights.iter().enumerate() {
            let r = Rect::new(rnd(x + i as f64 * (w + gap)), rnd(top), rnd(w), rnd(h));
            if *light == "green" {
                p.tile(s, r, "accent", 0, 4.0);
            } else {
                p.tile(s, r, if *light == "red" { "alert" } else { "dim" }, 2, 4.0);
            }
            if *light == "green" || *light == "red" {
                c.soften(r.inflate(p.px(8.0), p.px(8.0)), SOFT_LIGHT);
            }
        }
        x += lights_w;
    }
    let y = top + h / 2.0 - p.cap_shift(p.px(size)) as f64;
    for (text, look) in parts {
        let (color, level) = hangar_look(look);
        let r = p.text(s, text, (x, y), size, color, "midleft", 0);
        if level < 1.0 {
            c.soften(r, level);
        }
        x += p.measure(text, size).0 as f64 + space;
    }
}

fn draw_server(spot: &Spot, s: &mut Surface) {
    if !log_ok(spot) {
        return;
    }
    let gl = spot.gl.unwrap();
    let show = spot.item["show"].as_str().unwrap_or("both");
    let server = if !game_on(spot) {
        "GAME NOT RUNNING".to_string()
    } else if let Some(joined) = gl.joined_at {
        let parts = [gl.region.clone().unwrap_or_default(), hangar::format_countdown(util::now() - joined)];
        match show {
            "region" => parts[0].clone(),
            "time" => parts[1].clone(),
            _ => parts.join(" · "),
        }
    } else {
        "NOT ON A SERVER".into()
    };
    let (server, size) = fitting(spot, &server, 20.0);
    spot.p().text(s, &server, (spot.x, spot.y), size, "dim", "center", 0);
}

fn draw_stopwatch(spot: &Spot, s: &mut Surface) {
    let (watch, p) = (&spot.c.stopwatch, spot.p());
    let secs = watch.seconds();
    let color = if watch.running() {
        "fg"
    } else if secs >= 1.0 {
        "info"
    } else {
        "dim"
    };
    p.text(
        s,
        &hangar::format_countdown(secs),
        (spot.x, spot.y - p.cap_shift(p.px(34.0)) as f64),
        34.0,
        color,
        "center",
        0,
    );
}

fn draw_note(spot: &Spot, s: &mut Surface) {
    let text = spot.item["text"].as_str().unwrap_or("");
    if !text.is_empty() {
        let p = spot.p();
        let shift = if text.contains('\n') { 0 } else { p.cap_shift(p.px(24.0)) };
        p.text(
            s,
            text,
            (spot.x, spot.y - shift as f64),
            24.0,
            spot.item["color"].as_str().unwrap_or("info"),
            "center",
            0,
        );
    }
}

/// Draw one widget by itself, as if it were in the top area from top to bottom (the editor's pictures).
pub fn draw_one(
    page: &ShipPage,
    c: &Core,
    s: &mut Surface,
    gl: Option<&GameLogState>,
    item: &Json,
    top: f64,
    bottom: f64,
) {
    let sw = s.w as f64;
    let area = layout::area("top");
    let k = layout::SIZES.iter().find(|(n, _)| Some(*n) == item["size"].as_str()).map(|x| x.1).unwrap_or(1.0);
    let (t, b) = (sw * top, sw * bottom);
    let spot = Spot {
        page,
        c,
        gl,
        item,
        sw,
        widest: sw * area.width,
        k,
        u: sw * k,
        top: t,
        bottom: b,
        x: sw / 2.0,
        y: (t + b) / 2.0,
    };
    draw(&spot, s, item["type"].as_str().unwrap_or(""));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_and_times_read_well() {
        let d = [420.0, 999.4, 1500.0, 250e3, 4.2e6, 31.4e9].map(distance);
        assert_eq!(d, ["420 M", "999 M", "1.5 KM", "250 KM", "4.2 MM", "31.4 GM"]);
        let t = [-3.0, 65.4, 3729.0, 187200.0].map(duration);
        assert_eq!(t, ["0:00", "1:05", "1:02:09", "2D 4H"]);
    }

    #[test]
    fn long_text_is_wrapped_then_cut() {
        let p = Painter::new(&crate::config::defaults()["colors"], 1.0);
        let text = "DELIVER THE PACKAGES TO THE STATION'S FREIGHT ELEVATOR BEFORE THE TIME RUNS OUT";
        for (room, most) in [(200.0, 2), (300.0, 2), (400.0, 1), (4000.0, 2), (30.0, 2)] {
            let lines = wrapped(&p, text, 20.0, room, most);
            assert!(!lines.is_empty() && lines.len() <= most, "{lines:?}");
            assert!(lines.iter().all(|l| p.measure(l, 20.0).0 as f64 <= room || l == "..."), "{room}: {lines:?}");
        }
        assert_eq!(wrapped(&p, text, 20.0, 4000.0, 2), [text]);
        assert!(wrapped(&p, "", 20.0, 100.0, 2).is_empty());
    }

    #[test]
    fn shields_down_is_news_only_outside_nav() {
        let mut d = ShipData::new();
        d.power.insert("SHLD".into(), true);
        d.shield_faces = vec![1.0, 0.0, 0.5, 1.0];
        d.hull = Some(0.2);
        let texts = |d: &ShipData| damage_warnings(d).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
        assert_eq!(texts(&d), ["HULL 20%", "BACK SHLD DOWN"]);
        d.shield_faces = vec![0.0; 4];
        assert_eq!(texts(&d), ["HULL 20%", "SHIELDS DOWN"]);
        d.nav = true;
        d.hull = None;
        assert!(texts(&d).is_empty());
    }
}
