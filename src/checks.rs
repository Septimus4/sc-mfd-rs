//! Setup checks for the editor's Settings tab: is Star Citizen's telemetry switched on for your Windows account?
//! The game only sends its telemetry when the environment variable GRPC_CLIENT_SERVER_ENABLED is "true".
use crate::util;
use serde_json::Value;
use windows_sys::Win32::System::Registry::*;

pub const TELEMETRY_VAR: &str = "GRPC_CLIENT_SERVER_ENABLED";
const USER_KEY: &str = "Environment";
const SYSTEM_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

fn read(root: HKEY, key: &str, name: &str) -> Result<Option<String>, ()> {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        let k = util::wide(key);
        if RegOpenKeyExW(root, k.as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return Ok(None);
        }
        let n = util::wide(name);
        let mut buf = vec![0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let mut ty = 0u32;
        let r = RegQueryValueExW(h, n.as_ptr(), std::ptr::null(), &mut ty, buf.as_mut_ptr() as *mut u8, &mut size);
        RegCloseKey(h);
        match r {
            0 => Ok(Some(util::from_wide(&buf[..(size as usize / 2).min(buf.len())]))),
            2 => Ok(None),
            _ => Err(()),
        }
    }
}

/// True if the game's telemetry is switched on for you, False if it isn't, or None if Windows can't tell.
pub fn telemetry_enabled() -> Option<bool> {
    for (root, key) in [(HKEY_CURRENT_USER, USER_KEY), (HKEY_LOCAL_MACHINE, SYSTEM_KEY)] {
        match read(root, key, TELEMETRY_VAR) {
            Ok(Some(v)) => return Some(v.trim().eq_ignore_ascii_case("true")),
            Ok(None) => continue,
            Err(()) => {
                log::warn!("couldn't check whether telemetry is switched on");
                return None;
            }
        }
    }
    Some(false)
}

/// Switch the game's telemetry on for your Windows account. True if it worked.
pub fn turn_on_telemetry() -> bool {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        let k = util::wide(USER_KEY);
        if RegOpenKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, KEY_SET_VALUE, &mut h) != 0 {
            log::error!("couldn't switch telemetry on: the Environment key couldn't be opened");
            return false;
        }
        let n = util::wide(TELEMETRY_VAR);
        let v = util::wide("true");
        let r = RegSetValueExW(h, n.as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
        RegCloseKey(h);
        if r != 0 {
            log::error!("couldn't switch telemetry on (error {r})");
            return false;
        }
        let env = util::wide("Environment");
        let mut result = 0usize;
        windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
            windows_sys::Win32::UI::WindowsAndMessaging::HWND_BROADCAST,
            0x001A,
            0,
            env.as_ptr() as isize,
            0x0002,
            2000,
            &mut result,
        );
    }
    log::info!("switched on Star Citizen's telemetry for this Windows account");
    true
}

/// What's still to do on the editor's Setup list, in its order. Must match setupLeft in editor.js.
pub fn setup_left(state: &Value, keys_checked: bool) -> Vec<&'static str> {
    let mfd = &state["mfd"];
    let t = |v: &Value| v.as_bool().unwrap_or(false);
    let mut left = Vec::new();
    for (done, text) in [
        (t(&mfd["controls"]), "Connect the MFD's buttons"),
        (t(&mfd["screen"]), "Connect the MFD's screen"),
        (t(&mfd["mapped"]), "Map the MFD's buttons"),
        (t(&mfd["calibrated"]), "Calibrate the MFD's screen"),
        (state["telemetry"]["windows"] != Value::Bool(false), "Switch on the game's telemetry"),
        (t(&state["gamelog"]["reading"]), "Find Game.log"),
        (keys_checked, "Check the keys"),
    ] {
        if !done {
            left.push(text);
        }
    }
    left
}
