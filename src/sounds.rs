//! Optional sounds for the MFD's buttons: short, military-style sounds, made here so there are no sound files.
//!
//! Only pressing one of the buttons around the screen makes a sound. Each style has four:
//!   press     the button did its job
//!   armed     it's waiting for a second press (two rising)
//!   confirm   the MFD accepted a two-step input (two quick, high)
//!   refused   nothing was sent (two lower, falling)
use std::collections::HashMap;
use std::f64::consts::TAU;

pub const RATE: u32 = 44100;
pub const STYLES: [(&str, &str); 6] = [
    ("off", "Off"),
    ("switch", "Switch click"),
    ("tick", "Avionics tick"),
    ("chirp", "Keypad chirp"),
    ("tone", "Short tone"),
    ("comm", "Radio click"),
];
pub const VOLUMES: [i64; 4] = [25, 50, 75, 100];
pub const KINDS: [&str; 4] = ["press", "armed", "confirm", "refused"];

pub fn clean_style(style: Option<&str>) -> String {
    style.filter(|s| STYLES.iter().any(|(k, _)| k == s)).unwrap_or("off").to_string()
}

pub fn clean_volume(v: Option<i64>) -> i64 {
    v.filter(|v| VOLUMES.contains(v)).unwrap_or(50)
}

/// A small, repeatable random number source.
struct Rng(u64);
impl Rng {
    fn uniform(&mut self, a: f64, b: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        a + (b - a) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
    }
}

// not clamp(): a NaN (a zero-length sound) must come out as 0, not NaN
#[allow(clippy::manual_clamp)]
fn envelope(t: f64, length: f64, attack: f64, release: f64) -> f64 {
    let a = if attack > 0.0 { t / attack } else { 1.0 };
    let r = if release > 0.0 { (length - t) / release } else { 1.0 };
    a.min(r).min(1.0).max(0.0)
}

/// One sound, as numbers from about -1 to 1. pitch 1.0 is the usual one.
fn voice(style: &str, pitch: f64, rate: f64) -> Vec<f64> {
    let mut out = Vec::new();
    match style {
        "switch" => {
            let (mut rnd, mut last) = (Rng(7 * 0x9E37_79B9), 0.0);
            for i in 0..(rate * 0.018) as usize {
                let t = i as f64 / rate;
                let noise = rnd.uniform(-1.0, 1.0);
                let snap = noise - 0.7 * last;
                last = noise;
                out.push(
                    0.4 * snap * (-t / 0.0012).exp()
                        + 0.55 * (TAU * 1400.0 * pitch * t).sin() * (-t / 0.0035).exp()
                        + 0.45 * (TAU * 180.0 * pitch * t).sin() * (-t / 0.007).exp(),
                );
            }
        }
        "tick" => {
            let f = 2400.0 * pitch;
            for i in 0..(rate * 0.026) as usize {
                let t = i as f64 / rate;
                out.push(
                    ((TAU * f * t).sin() + 0.3 * (TAU * 2.0 * f * t).sin())
                        * (t / 0.0005).min(1.0)
                        * (-t / 0.005).exp(),
                );
            }
        }
        "chirp" => {
            let (length, mut phase) = (0.030, 0.0);
            for i in 0..(rate * length) as usize {
                let t = i as f64 / rate;
                phase += TAU * (1500.0 + 1100.0 * t / length) * pitch / rate;
                out.push(phase.sin() * envelope(t, length, 0.002, 0.008));
            }
        }
        "tone" => {
            let (length, f) = (0.045, 880.0 * pitch);
            for i in 0..(rate * length) as usize {
                let t = i as f64 / rate;
                let square = (TAU * f * t).sin() + (TAU * 3.0 * f * t).sin() / 3.0 + (TAU * 5.0 * f * t).sin() / 5.0;
                out.push(0.8 * square * envelope(t, length, 0.002, 0.010));
            }
        }
        _ => {
            let (mut rnd, mut y1, mut y2) = (Rng(11 * 0x9E37_79B9), 0.0, 0.0);
            let (r, w) = (0.94, TAU * 2400.0 * pitch / rate);
            for i in 0..(rate * 0.028) as usize {
                let t = i as f64 / rate;
                let y = rnd.uniform(-1.0, 1.0) + 2.0 * r * w.cos() * y1 - r * r * y2;
                y2 = y1;
                y1 = y;
                out.push(0.12 * y * envelope(t, 0.028, 0.001, 0.020) * if t < 0.004 { 1.0 } else { 0.55 });
            }
        }
    }
    out
}

fn parts(kind: &str) -> &'static [(f64, f64)] {
    match kind {
        "armed" => &[(1.0, 0.0), (1.5, 0.075)],
        "confirm" => &[(1.5, 0.0), (1.5, 0.065)],
        "refused" => &[(0.62, 0.0), (0.5, 0.095)],
        _ => &[(1.0, 0.0)],
    }
}

fn loudness(sound: &[f64], rate: f64) -> f64 {
    let n = ((rate * 0.06) as usize).min(sound.len());
    (sound[..n].iter().map(|v| v * v).sum::<f64>() / (rate * 0.06)).sqrt()
}

/// A whole sound, as numbers from -1 to 1. Every style is about as loud as the others.
pub fn samples(style: &str, kind: &str, rate: f64) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for (pitch, start) in parts(kind) {
        let v = voice(style, *pitch, rate);
        let at = (start * rate) as usize;
        let peak = v.iter().fold(0.0f64, |m, x| m.max(x.abs())).max(1e-9);
        let mut level = (0.16 / loudness(&v, rate).max(1e-9)).min(0.9 / peak);
        if kind == "refused" {
            level *= 0.85;
        }
        if out.len() < at + v.len() {
            out.resize(at + v.len(), 0.0);
        }
        for (i, x) in v.iter().enumerate() {
            out[at + i] += x * level;
        }
    }
    out.into_iter().map(|v| v.clamp(-0.98, 0.98)).collect()
}

/// A WAV file in memory: 16-bit mono.
pub fn wav(style: &str, kind: &str, volume: i64) -> Vec<u8> {
    let gain = (clean_volume(Some(volume)) as f64 / 100.0).powf(1.2);
    let data: Vec<u8> = samples(style, kind, RATE as f64)
        .iter()
        .flat_map(|v| ((v * gain * 32767.0).round() as i16).to_le_bytes())
        .collect();
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

/// Plays a sound for a button press, if you've chosen one. A problem with the sound device never stops the app.
pub struct ButtonSounds {
    pub style: String,
    pub volume: i64,
    sounds: HashMap<&'static str, Vec<u8>>,
    pub problem: String,
}

impl ButtonSounds {
    pub fn new(style: Option<&str>, volume: Option<i64>) -> Self {
        ButtonSounds {
            style: clean_style(style),
            volume: clean_volume(volume),
            sounds: HashMap::new(),
            problem: String::new(),
        }
    }

    /// Change the style or volume. Anything that isn't one of the choices is ignored.
    pub fn set(&mut self, style: Option<&str>, volume: Option<i64>) {
        if let Some(s) = style.filter(|s| STYLES.iter().any(|(k, _)| k == s)) {
            self.style = s.to_string();
        }
        if let Some(v) = volume.filter(|v| VOLUMES.contains(v)) {
            self.volume = v;
        }
        self.close(); // never free a sound that's still playing
        self.problem.clear();
    }

    pub fn prepare(&mut self) {
        self.ready();
    }

    fn ready(&mut self) -> bool {
        if self.style == "off" || !self.problem.is_empty() {
            return false;
        }
        if self.sounds.is_empty() {
            for kind in KINDS {
                self.sounds.insert(kind, wav(&self.style, kind, self.volume));
            }
            log::info!("button sounds: {}, {}%", self.style, self.volume);
        }
        true
    }

    pub fn play(&mut self, kind: &str) {
        if !KINDS.contains(&kind) || !self.ready() {
            return;
        }
        let Some(data) = self.sounds.get(kind) else { return };
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        // the sound's bytes stay in self.sounds while it plays
        let ok = unsafe {
            PlaySoundW(data.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT)
        };
        if ok == 0 {
            self.problem = "the sound device couldn't play it".into();
            log::warn!("button sounds can't be played: {}", self.problem);
        }
    }

    pub fn close(&mut self) {
        use windows_sys::Win32::Media::Audio::PlaySoundW;
        unsafe {
            PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        }
        self.sounds.clear();
    }
}
