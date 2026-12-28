//! Setup checks for the editor's Settings tab and MENU: what's still to do.
use serde_json::Value;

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
        (!t(&state["telemetry"]["needs_you"]), "Switch on the game's telemetry"),
        (t(&state["gamelog"]["reading"]), "Find Game.log"),
        (keys_checked, "Check the keys"),
    ] {
        if !done {
            left.push(text);
        }
    }
    left
}
