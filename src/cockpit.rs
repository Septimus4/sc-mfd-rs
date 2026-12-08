//! Runs every MFD (station) in one loop on the main thread. The loop sleeps until the first MFD that's due for a
//! frame, or until a window message arrives; each message goes to the MFD whose window it's for. Each MFD keeps its
//! own frame rate, so one that's animating doesn't make the others draw more often.
//!
//! When any MFD stops (Exit in the tray, or a preview window closed), they all stop.
use crate::app::App;
use crate::util;
use crate::window;

/// A frame is drawn this early rather than sleeping again for a moment (the wait is only good to about a
/// millisecond anyway).
const SLACK_S: f64 = 0.002;

pub fn run(apps: &mut [App]) {
    if apps.is_empty() {
        return;
    }
    let start = util::mono();
    let mut last: Vec<f64> = vec![start; apps.len()];
    while apps.iter().all(|a| a.running()) {
        let due = |i: usize, a: &App| last[i] + 1.0 / a.frame_rate();
        let next = apps.iter().enumerate().map(|(i, a)| due(i, a)).fold(f64::INFINITY, f64::min);
        window::wait(next - util::mono());
        let mut poked = vec![false; apps.len()];
        for (id, e) in window::pump() {
            for (i, a) in apps.iter_mut().enumerate() {
                // 0 = for every window (the app being asked to quit)
                if id == 0 || a.owns_window(id) {
                    a.window_event(e.clone());
                    poked[i] = true;
                }
            }
        }
        let now = util::mono();
        for i in 0..apps.len() {
            // a click or key is answered straight away; otherwise each MFD draws at its own rate
            if poked[i] || now + SLACK_S >= last[i] + 1.0 / apps[i].frame_rate() {
                let dt = (now - last[i]).max(0.0);
                last[i] = now;
                apps[i].step(dt);
            }
        }
        // a knob on the UFC or HUD panel (run by MFD 1) can set every MFD's brightness or lights
        let levels: Vec<(String, f64)> = apps.iter_mut().flat_map(|a| a.take_mfd_levels()).collect();
        for (job, at) in levels {
            for a in apps.iter_mut() {
                a.set_mfd_level(&job, at);
            }
        }
    }
}
