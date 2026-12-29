# Hardware

The panels SC MFD drives, how it finds them, and what it sends them. The WinWing (WINCTRL) ones all use USB vendor id
`0x4098`; MOZA's, `0x346E`, are [further down](#moza-panels).

## Devices

| Panel | USB product id | How it's used |
|---|---|---|
| CarrierAce MFD, left / centre / right | `BEE1` / `BEE0` / `BEE2` (part `0xBE0D`) | its screen is a DisplayLink monitor (the page is drawn there); its 20 buttons, rockers and BRT knob are a game controller; its button lights take a lamp command |
| 32 MCDU (CAPTAIN / OBSERVER / CO-PILOT) | `BB36` / `BB3A` / `BB3E` (part `0xBB32`) | a 24x14 text screen with a font uploaded at start, 74 keys, lamps |
| CarrierAce UFC 2 + HUD control panel | `BBDE` (UFC part `0xBBD0`, HUD part `0xBE0E`) | a segment glass, 54 buttons, 7 knobs, key lights, glass backlight, HUD panel lights |
| CarrierAce UFC (first model) + HUD | `BEDE` (UFC part `0xBED0`) | as the UFC 2 |
| 32 ECAM | `BB70` (part `0xBB70`) | 22 keys (a game controller), a lamp on 14 of them, backlight |
| 32 FCU, with or without EFIS | `BB10` alone, `BC1D` + EFIS-L, `BC1E` + EFIS-R, `BA01` + both (parts `0xBB10`, `0xBF0D`, `0xBF0E`) | SPD/HDG/ALT/V/S glass, each EFIS's 4-digit glass, lamps, keys and knobs (a game controller). New: not yet checked on a real one |

Each panel is found by its USB ids, and found again when it's plugged back in (the tray's hidden window hears Windows
say a device came or went; without it, the app looks every few seconds). Run `SC-MFD.exe --list` to see what it
finds.

Not driven yet: the F/A-18 PTO 2 (see below). The Orion throttle and the rudder pedals are left to Star Citizen.

## What is sent to a panel

These panels also accept commands that change their firmware or their settings, so the app only ever sends a short,
fixed list, checked in code just before anything is written:

| Panel | The only reports that leave the app |
|---|---|
| MFD | the lamp command (SET_LEDX, `0x49` on report `0x02`), for the button lights; to the screen (DDC/CI), only its power mode (VCP `0xD6`) and backlight (VCP `0x10`) |
| MCDU | screen reports (`0xF0`, `0xF2`) and the lamp command |
| UFC + HUD | the lamp command and the glass command (SET_LCDS, `0x4C`) |
| ECAM | the lamp command |
| FCU + EFIS | the lamp command, to the FCU, EFIS-L and EFIS-R parts only, and the glass data and commit reports (`0xF0`, in the two fixed shapes) |

| MOZA FMP18 | nothing: neither its lights nor its screens' own settings |
| MOZA MA3F, MB7F | the handshake; answers on the three connections the panel opens (settings, text, a token it wants back); four settings (the time, the protocol's version, the screen's brightness, whose pages it shows); three light commands (a group's mode, a group's brightness, one lamp) and the two that read the first of these back |

Anything else is refused and logged (`refused to send ...`). The tests check these guards: `hid::tests`,
`mcdu::tests::only_lamps_and_screen_reports_go_out`, `ufc::tests::only_lamps_and_the_glass_are_built`,
`ecam::tests::only_lamp_commands_are_built`, `fcu::tests::only_lamps_and_the_glass_go_out`,
`moza::tests::only_listed_commands_may_go_out`. The protocol notes, and where they came from, are in [DESIGN.md](DESIGN.md) (section 4) and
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

## The ECAM

Its keys, as Windows numbers them (checked on the panel): 1 blank, 2 T.O CONFIG, 3 blank, 4 EMER CANC, 5 ENG, 6 BLEED,
7 PRESS, 8 ELEC, 9 HYD, 10 FUEL, 11 APU, 12 COND, 13 DOOR, 14 WHEEL, 15 F/CTL, 16 ALL, 17 CLR (left), 18 blank,
19 STS, 20 RCL, 21 blank, 22 CLR (right). Its lamps are in the table below. To check them on your own panel, with the
app closed: `cargo test --release ecam_key_capture -- --ignored --nocapture` (read only) and `ecam_lamp_check`.

## The FCU and EFIS

Driven from the notes below, but not yet checked on a real FCU, so it's off until switched on. Its key numbers come
from the same notes: 1-32 on the FCU, 33-64 on the left EFIS, 65-96 on the right. To check it on your own panel, with
the app closed: `cargo test --release fcu_key_capture -- --ignored --nocapture` (read only, prints each key's number)
and `fcu_glass_check` (lights the glass and the lamps one step at a time, asking you what you see).

## Protocol notes: FCU, EFIS, ECAM and the F/A-18 PTO 2

The PTO 2 isn't driven yet; the FCU and ECAM are, from these notes. These notes come from two open-source drivers, read but not run here:
[rswilem/winctrl-xplane-plugin](https://github.com/rswilem/winctrl-xplane-plugin) (GPL-3.0, like this app) for the
FCU, EFIS and ECAM, and [ExoLightFR/PTO2-for-BMS](https://github.com/ExoLightFR/PTO2-for-BMS) (MIT) for the PTO 2.
The FCU stays off until you switch it on, and nothing goes to the PTO 2 until it has been checked on the real one, one command at a time.

| Panel | USB product id | Inputs | Outputs |
|---|---|---|---|
| FCU, with or without EFIS | `BB10` FCU alone, `BC1D` + EFIS-L, `BC1E` + EFIS-R, `BA01` + both | report 1: bytes 1-4 FCU buttons, 5-8 EFIS-L, 9-12 EFIS-R | lamps; the SPD/HDG/ALT/VS glass; each EFIS's QNH glass |
| ECAM control panel | `BB70` | report 1: 11 bytes of buttons | lamps |
| PTO 2 (F/A-18 take-off panel) | `BF05` | a game controller | lamps (checked only on firmware 1.04) |

The EFIS panels plug into the FCU, so the three are one USB device; the product id says which are there.

**Lamps** use the same command as the MFD, MCDU and UFC: report `0x02`, then a panel byte, a group byte,
`00 00 03 49`, the lamp, its level, and five zeros. The panel and group bytes are `10 BB` for the FCU, `0D BF` for
EFIS-L, `0E BF` for EFIS-R, `70 BB` for the ECAM and `05 BF` for the PTO 2.

| Panel | Lamp numbers |
|---|---|
| FCU | 0 backlight, 1 glass backlight, 2 all green lamps' level; on/off: 3 LOC, 5 AP1, 7 AP2, 9 A/THR, 11 EXPED, 13 APPR; 30 EXPED backlight |
| EFIS (each) | 0 backlight, 1 glass backlight, 2 green lamps' level; on/off: 3 FD, 4 LS, 5 CSTR, 6 WPT, 7 VOR.D, 8 NDB, 9 ARPT |
| ECAM | 0 backlight, 1 all lamps' level, 3 EMER CANC level; on/off: 4 ENG, 5 BLEED, 6 PRESS, 7 ELEC, 8 HYD, 9 FUEL, 10 APU, 11 COND, 12 DOOR, 13 WHEEL, 14 F/CTL, 15 CLR (left), 16 STS, 17 CLR (right) |
| PTO 2 | 0 backlight, 1 gear handle (0-255), 2 button lamps' level, 3 flags' level; on/off: 4 MASTER CAUTION, 5 JETT, 6-10 stations CTR, LI, LO, RO, RI, 11 FLAPS, 12 NOSE, 13 FULL, 14 RIGHT, 15 LEFT, 16 HALF, 17 HOOK |

**The FCU's glass** takes a 64-byte `0xF0` report holding segment bytes for SPD (3 digits), HDG (3), ALT (5) and V/S
(4) plus flag bits (SPD/MACH, HDG/TRK, LVL/CH, the managed dots), then a short commit report. **Each EFIS's glass**
takes the same pair with its own panel byte, for 4 digits and the QFE/QNH flags. Both carry a packet counter.

**Plan**: in Star Citizen terms the FCU glass shows speed, heading, altitude and vertical speed (or anything chosen,
as for the UFC windows), its lamps follow states (AP1 = coupled, A/THR = cruise control, LOC = ...), and its knobs
and buttons send keybinds. Each EFIS shows a number of its own (quantum fuel, hydrogen...) with states on its lamps.
The ECAM's lamps make a caution panel (ENG, ELEC, FUEL, HYD... lit when that system warns) and its keys send keybinds
or change MCDU pages. The PTO 2's gear handle lamp follows the gear in transit, its flags the gear and flaps states,
MASTER CAUTION the cautions. Each gets a face on the editor's Cockpit tab, like the others.

## MOZA panels

**Written from notes, and not tried on a real panel.** The tests run the MA3F's and MB7F's protocol against a made-up
panel built from the same notes, so they show that the code follows the notes, not that a real panel agrees.

| Panel | USB product id | How it's used |
|---|---|---|
| FMP18 left and right DDI | `1301`, both | an 800x800 monitor; a game controller |
| FMP18 AMPCD | `1302` | an 800x800 monitor; a game controller |
| FMP18 front panel | `1300` | not used |
| MA3F (Airbus MCDU) | `1305` | a USB serial port for its screen, lamps and lights; a game controller for its keys |
| MB7F (Boeing CDU) | `1306` | as the MA3F |

**The FMP18's buttons**, as [JoystickProfiler2](https://github.com/Holdi601/JoystickProfiler2) lists them from one
user's setup:

| Buttons | DDI | AMPCD |
|---|---|---|
| 1-5 | left side, going down | the same |
| 6-10 | bottom, left to right | the same |
| 11-15 | right side, going up | the same |
| 16-20 | top, right to left | the same |
| 21, 22, 23 | knob: OFF, NIGHT, DAY | NGT, DAY, SYM down |
| 24, 25 | BRT left, right | SYM up, GAIN down |
| 26, 27 | CONT left, right | GAIN up, CONT down |
| 28 | (perhaps BRT pushed) | CONT up |
| 29 | CONT pushed | |

The AMPCD's OFF / BRT knob is the axis Rx. Where the labels go was measured on MOZA's own picture of a DDI.

**The MA3F and MB7F** draw text themselves, in 24 columns and 14 rows, from fonts of their own. The port runs at
2,000,000 baud with DTR on. What goes over it is described at the top of `src/moza.rs`; it's ported from
[MobiFlight](https://github.com/MobiFlight/MobiFlight-Connector)'s library and its Python port, moza-fcd-py, whose
author used it on a real MB7F. Two things to know:

- Grey text is sent as white, because older panel software shows grey as black.
- The two projects disagree on the MB7F's buttons 39-41. The app has SP, DEL, / (found on a real one).

The MA3F's lamps: 0 FM1, 1 IND, 2 RDY, 3 the dash, 4 FM2, 5 FAIL, 6 FM, 7 MCDU MENU. The MB7F's: 0 CALL, 1 FAIL,
2 EXEC, 3 MSG, 4 OFST.

## SimAppPro

WinWing's SimAppPro can run alongside, but don't let both drive the same thing: if SimAppPro sets an MFD's backlight or
writes to the UFC, whichever wrote last wins.
