# Hardware

The WinWing (WINCTRL) panels SC MFD drives, how it finds them, and what it sends them. All of them use USB vendor id
`0x4098`.

## Devices

| Panel | USB product id | How it's used |
|---|---|---|
| CarrierAce MFD, left / centre / right | `BEE1` / `BEE0` / `BEE2` (part `0xBE0D`) | its screen is a DisplayLink monitor (the page is drawn there); its 20 buttons, rockers and BRT knob are a game controller; its button lights take a lamp command |
| 32 MCDU (CAPTAIN / OBSERVER / CO-PILOT) | `BB36` / `BB3A` / `BB3E` (part `0xBB32`) | a 24x14 text screen with a font uploaded at start, 74 keys, lamps |
| CarrierAce UFC 2 + HUD control panel | `BBDE` (UFC part `0xBBD0`, HUD part `0xBE0E`) | a segment glass, 54 buttons, 7 knobs, key lights, glass backlight, HUD panel lights |
| CarrierAce UFC (first model) + HUD | `BEDE` (UFC part `0xBED0`) | as the UFC 2 |

Each panel is found by its USB ids, and found again when it's plugged back in (the tray's hidden window hears Windows
say a device came or went; without it, the app looks every few seconds). Run `SC-MFD.exe --list` to see what it
finds.

Not driven yet: the ECAM (`BB70`). The Orion throttle and the rudder pedals are left to Star Citizen.

## What is sent to a panel

These panels also accept commands that change their firmware or their settings, so the app only ever sends a short,
fixed list, checked in code just before anything is written:

| Panel | The only reports that leave the app |
|---|---|
| MFD | the lamp command (SET_LEDX, `0x49` on report `0x02`), for the button lights; to the screen (DDC/CI), only its power mode (VCP `0xD6`) and backlight (VCP `0x10`) |
| MCDU | screen reports (`0xF0`, `0xF2`) and the lamp command |
| UFC + HUD | the lamp command and the glass command (SET_LCDS, `0x4C`) |

Anything else is refused and logged (`refused to send ...`). The tests check these guards: `hid::tests`,
`mcdu::tests::only_lamps_and_screen_reports_go_out`, `ufc::tests::only_lamps_and_the_glass_are_built`. The protocol
notes, and where they came from, are in [DESIGN.md](DESIGN.md) (section 4) and
[THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md).

## UFC 2 and HUD buttons

As Windows (and Star Citizen's joystick binds) number them. Each switch position is a button of its own, down while
the switch is there.

| Buttons | Control |
|---|---|
| 1 | I/P |
| 2-10, 12 | keys 1-9, 0 |
| 11, 13 | CLR, ENT |
| 14-18 | option buttons 1-5 |
| 19 | EMCON |
| 20-26 | A/P, IFF, TCN, ILS, D/L, BCN, ON/OFF |
| 27, 28, 29 | COMM 1 knob left, right, push |
| 30, 31, 32 | COMM 2 knob left, right, push |
| 39, 40, 41 | ADF 1, OFF, 2 |
| 65, 66, 67 | HUD REJ: NORM, REJ 1, REJ 2 |
| 68, 69 | HUD DAY, NIGHT |
| 70, 71, 72 | HUD video: W/B, VID, OFF |
| 73, 74 | HUD ALT: BARO, RDR |
| 75, 76, 77 | HUD attitude: INS, AUTO, STBY |
| 80, 79, 78 | HUD HDG: left, middle, right (springs back to the middle) |
| 83, 82, 81 | HUD CRS: left, middle, right (springs back to the middle) |

The knobs are axes of the same game controller:

| Axis | Knob | Does by default |
|---|---|---|
| 0 | HUD SYM BRT | the UFC and HUD backlights |
| 1 | HUD BLK LVL | nothing |
| 2 | HUD BAL | nothing |
| 3 | COMM 1 volume | nothing |
| 4 | COMM 2 volume | nothing |
| 5 | UFC BRT | the glass brightness |
| 7 | HUD AOA indexer | nothing |

## The UFC glass

The glass is a segment display: 2 letters and 7 digits for the scratchpad, five 4-letter option windows with a ":"
cue each, and two 2-digit COMM windows. The segment map (`assets/ufc/ufc1.json`) matches the one WinWing's SimAppPro
uses. Letters look a little short (A, N, R, T) because the glass has no corner segments; that's the hardware.

## SimAppPro

WinWing's SimAppPro can run alongside, but don't let both drive the same thing: if SimAppPro sets an MFD's backlight or
writes to the UFC, whichever wrote last wins.
