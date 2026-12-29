# SC MFD: design and plan

Status: draft, 2026-12-07. Covers the app as it is (v0.1), what v0.2 adds (several MFDs), and where it
should go from there. It's written for people who play Star Citizen with a HOTAS or HOSAS and a cockpit of button
boxes and screens, and for whoever works on the code.

Contents:

1. [Who it's for, and what they need](#1-who-its-for-and-what-they-need)
2. [What the game tells us](#2-what-the-game-tells-us)
3. [Architecture](#3-architecture)
4. [Several MFDs](#4-several-mfds)
5. [Features](#5-features)
6. [Configuration](#6-configuration)
7. [Usability](#7-usability)
8. [Roadmap](#8-roadmap)
9. [Hardware test plan](#9-hardware-test-plan)
10. [Risks](#10-risks)

---

## 1. Who it's for, and what they need

### The players

| Who | Setup | What they want from the MFDs |
|---|---|---|
| **Sim cockpit builder** | 2 to 4 CarrierAce MFDs around a main screen, often in VR or with head tracking | Every MFD showing something different and useful, with real buttons for what the game hides in menus. Looks like a real cockpit. |
| **Bounty hunter / dogfighter** | HOSAS + 1 to 3 MFDs | Combat data at a glance: shields per face, countermeasures left, weapons ready, missile warning, HIT flash. No digging through the mobiGlas mid-fight. |
| **Hauler / explorer** | HOTAS + 1 or 2 MFDs | Quantum, fuel, landing gear, ATC, doors, power. Long flights, so it must stay out of the way and turn itself off. |
| **Industrial (mining, salvage)** | 1 or 2 MFDs | Mode switching, power juggling, cargo and capability info. |
| **Multi-crew** | Pilot plus gunners on their own PCs | A gunner's MFD shows the gunner's view (turret, weapons), not the pilot's. |
| **Streamer** | Any | Something that looks good on camera, and a way to show the MFD picture on stream. |

### What every one of them needs (must-have)

- **Zero fuss at game time.** It starts with Windows, wakes up when Star Citizen starts, sleeps when it closes, and
  never steals focus from the game. A gamer won't alt-tab to fix it.
- **Never miss a press.** Buttons must reach the game every time, in the right order, even with three MFDs pressed at
  once. A key combo from one MFD must never interleave with another's.
- **Readable in a dark room and in VR.** High contrast, big type, brightness that follows the room (backlight, button
  lights, glow), and colours that work for colour-blind players.
- **Fast to set up.** Plug in, it finds the MFDs, a short wizard maps the buttons, and the default panels already work
  with the game's default keybinds.
- **Survives patches.** The game changes every patch. When telemetry moves, the app keeps working on keybinds and
  Game.log and says what's missing, instead of breaking.
- **Light.** It runs next to a game that eats every CPU cycle and all the VRAM. Target: under 1% CPU per MFD while
  idle, under 3% at 30 fps, no GPU use, under 50 MB of memory.
- **Safe.** Nothing it does can get you banned: no memory reading, no injection, only keybinds, the game's own
  telemetry and Game.log. Destructive actions (self-destruct, eject, power off) need a deliberate press.

### What makes it great (nice-to-have)

- Per-ship panels that switch by themselves when you sit down in a ship.
- Situation pages: landing, quantum, combat and on-foot pages that come up by themselves.
- Alerts you feel: the MFD frame flashes on HIT and missile lock, with a sound if you want one.
- Live state on the buttons: a gear button that shows DOWN, a lights button that glows when the lights are on.
- Shareable panel packs ("my Cutlass setup") that others can import.
- A look that suits the ship's manufacturer (Aegis blue, Drake amber, Origin white).
- A phone or tablet as an extra MFD.

---

## 2. What the game tells us

The app uses three sources. Each one can fail on its own, and the app must work, less richly, without any of them.

### 2.1 Telemetry (gRPC)

Star Citizen can host a local gRPC service, `sc.game.telemetry.v1.GameTelemetryService`. Since 5.0 it's official, with
[documentation](https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/telemetry/). It sends a full snapshot about
20 times a second. The app reads the schema from `StarCitizen.exe` (`sctelemetry.rs`), so it follows each patch, and
falls back to [`telemetry-schema-live.proto`](telemetry-schema-live.proto), built in, when it can't: the game's
anti-cheat may not say where its exe is. `SC-MFD.exe --telemetry-schema <StarCitizen.exe>` prints a build's own.

**Turning it on**: Game Telemetry in the game's options (Comms, FOIP, VR & Head Tracking), or
`server.game.telemetry.enabled = 1` in USER.cfg. It listens on 127.0.0.1:2942.

**The passphrase.** Every call needs `authorization: Bearer <passphrase>`. `passphrase.rs` finds it in USER.cfg or the
newest profile's `attributes.xml`; `config.json`'s wins. When it can't tell which install is running, it tries each one's in turn, newest first. One it
found is only sent to this PC.

| The call ends with | The app says |
|---|---|
| connection refused | TELEMETRY OFF IN GAME |
| 16 UNAUTHENTICATED, none sent; 14 UNAVAILABLE | NO PASSPHRASE FOUND |
| 16 UNAUTHENTICATED | PASSPHRASE REFUSED, once every install's has been tried |
| 8 RESOURCE_EXHAUSTED (too many wrong ones) | what it said before |

A frame is a snapshot: a part that's missing doesn't apply now, and a `sequence` that stops means the data is frozen.
The one exception is the tracked contract, whose details are only sent when they change.

**What it carries** (since 4.10 unless marked), and what the app does with it:

| Data | Fields | Used now | Plan |
|---|---|---|---|
| Ship identity | name, class_name, type | ship name, per-ship panels | manufacturer theme |
| Cautions | 10 annunciators: PWR WPN THR SHLD COOL QDRV RADR PROX HIT MISL, each nominal / off / minor / major, steady or flashing | caution lights, HIT and MISL alerts | drive button lights and alert colour per caution |
| Power | 9 on/off groups | power widget | live state on power buttons |
| Flight modes | coupled, ESP, gravity comp, G-safe, cruise, speed limiter, prox assist (+landing), stability, wind comp, command behaviour: each enabled + active | modes widget, "flying itself" | live state on IFCS buttons |
| Flight state | landed, gear, VTOL, transformation (retracted / deploying / deployed / retracting) | LANDED | gear/VTOL buttons with transit animation, landing page |
| Instruments | speed, VSI, G (+ session peak), heading, altitude, radar altitude, air density, hydrogen, quantum fuel, boost (engaged, output, reserves, critical) | flight, heading, fuel, boost widgets | quantum fuel, altitude tape, radar-altitude landing aid, air density |
| HUD settings | advanced HUD SCM/NAV, labels, course prediction, light amplification | not yet | button state |
| Weapons | preset index and name; each weapon's name, powered, ready, in preset; gimbals locked, staggered fire, pips, convergence | gunner detection | weapons page, gimbal-lock state, guns-mode inference |
| Countermeasures | decoys and noise, amount left | not yet | CM counter on the combat page, low-CM warning |
| You | health, oxygen (0..1), hunger, thirst, body temperature, heart rate, gravity, pressure, intoxication; on foot / EVA / seated; crew role; seat; aUEC | vitals widget, seated | on-foot page, EVA oxygen countdown, gunner station switching |
| Environment | outside temperature, radiation, breathable air | status widget | radiation warning |
| Events | spawn, dead, enter seat, leave seat, respawn, downed | not yet | page changes on enter/leave seat, "downed" alert |
| Force feedback | axis resistance/damping, gunfire, stick shaker | no | out of scope (for FFB sticks) |
| Turret | light amplification | no | turret page |
| **5.0 adds** | hull; shield level and faces (1 = bubble, 2, or 4: front, back, left, right); master mode and spooled; quantum drive state, spool, calibration, destination, distance, time left; operator mode; location, jurisdiction, armistice; tracked contract; CrimeStat; manufacturer | shields, mode, jump, where, contract, body widgets; warnings; NAV button light; maker's colors | |

**What it doesn't carry:** targets, radar contacts, scan results, server, power pips, cargo, missile count. Game.log fills
some of these gaps; keybinds do the rest.

**Writes (5.0, not used yet).** `TriggerGameAction` presses one of 112 allowlisted actions without a keybind: lights,
gear, VTOL, IFCS toggles, NAV/SCM, operator modes, power per group, quantum, radar ping (the only holdable action),
docking, ATC, hail, flight ready, eject, self-destruct, emotes. No axes, no weapons fire, no countermeasures, no pips.
The answer says whether it worked: OK, unknown, not available in this seat, rate limited, failed. Door and port actions
fail on every ship tested so far. This is a big step for the MFD:

- No keybinds to keep in sync for those actions: they work whatever the player has bound.
- No focus problems: the press doesn't go through the keyboard, so it works with the game in the background.
- Confirmation: the reply says whether the action reached the game.

So a button can carry a **game action**, a **keybind**, or both, with the action tried first when the game offers it
and the keybind as the fallback. See §5.4.

### 2.2 Game.log

Always there, nothing to turn on. The app follows it read-only (`gamelog.rs`) for: zone (armistice, monitored),
jurisdiction, server region and time on it, star system, joining and leaving the PU, and death. It's the fallback when
telemetry is off, and the only source of location data.

### 2.3 Keybinds

The original way, and still the base. A button sends its keys with `SendInput` scan codes, only while Star Citizen
has focus (unless the player turns that off). It works on every build and every channel, and it's the only way to
fire countermeasures, missiles, scanning and anything else that's not on the action allowlist.

### 2.4 Rules for using the data

- **Stale is not off.** No frame for 3 s means *unknown*: draw it dimmed, never as "power off" or "gear up".
- **Absent is not false.** A missing optional section means this ship doesn't have it: hide the widget, don't show 0.
- **Sentinels.** Altitude is FLT_MAX with no reference body; each vital comes with its own maximum; the G
  max is a session peak; names end in an entity id (`_000000000001`) that must be stripped.
- **Privacy.** The stream carries the aUEC balance. Never log it, never put it in a recording or a screenshot sent to
  the editor unless the player asks.
- **One connection.** All MFDs share one telemetry stream (§4), however many there are.

---

## 3. Architecture

### 3.1 Now (v0.1, one MFD)

One process, one `SC-MFD.exe`. The main thread runs the app loop; worker threads do anything that can block.

```
             ┌──────────────── main thread ────────────────┐
HID reader ─▶│ InputManager ─▶ App ─▶ pages / widgets ─▶ render ─▶ Window (DisplayLink screen)
 (thread)    │                 │                            │
             │                 ├─▶ KeySender ─────────────────────▶ SendInput (thread)
gRPC stream ─▶ GameTelemetry ─▶│ LiveTelemetry ─▶ Situation   │
 (thread)    │                 │                            │
Game.log ───▶│ GameLog ───────▶│                            │
 (thread)    │ Tray, Mirror, Releases, Hangar, GameWatch     │
             └──────────────────────────────────────────────┘
Editor = SC-MFD.exe --editor: local HTTP server on 127.0.0.1, its own process, live preview built from the same code.
```

- `App` owns a `Core` (all the shared state) and the `Pages`. Pages ask for changes through requests in `Core.req`
  instead of calling back into `App`.
- Everything that can block (HID reads, DDC/CI screen commands, key sending, gRPC, Game.log, HTTP) is on its own
  thread and talks to the main thread through channels or `Latest<T>` workers that keep only the newest request.
- The loop sleeps in `MsgWaitForMultipleObjects` until the next frame is due or a window message arrives. It runs at
  30 fps while something moves, slower when the picture is still, and at 10 fps with the screen off.

### 3.2 v0.2: stations

Each MFD is a **station**: its own input device, screen, button lights, window, pages, panels, profile switch and
saved state. The things there's only one of in the game or the PC are **shared services**, made once and handed to
every station.

```
                        ┌───────────── Shared ─────────────┐
                        │ GameTelemetry (one gRPC stream)  │
                        │ GameLog, ShipList, Hangar        │
                        │ GameWatch (is the game running?) │
                        │ Releases                         │
                        │ Keys (one SendInput queue)       │
                        └──────┬───────────┬───────────┬───┘
                               │           │           │
        ┌──────────────────────▼──┐ ┌──────▼─────────┐ ┌▼───────────────┐
        │ Station 1 (primary)     │ │ Station 2      │ │ Station 3      │
        │ HID #1, screen #1,      │ │ HID #2,        │ │ HID #3,        │
        │ lights #1, my-setup/    │ │ screen #2,     │ │ screen #3,     │
        │ + tray, mirror, startup │ │ my-setup/mfd2/ │ │ my-setup/mfd3/ │
        └─────────────────────────┘ └────────────────┘ └────────────────┘
                     one loop (cockpit.rs) drives every station
```

- **One loop, one thread.** `cockpit::run` waits for the earliest station that's due, pumps window messages once and
  routes each one to the station whose window it is (by HWND), then updates and draws only the stations that are due.
  With one MFD it behaves exactly like v0.1.
- **Keys are shared** behind one mutex (`keys::SharedKeys`), so a combo from MFD 2 can't land in the middle of one
  from MFD 1.
- **The primary station** (MFD 1) also owns the tray icon, "Show on MFD" and the start-with-Windows check. Exit in
  the tray, or closing any preview window, stops every station.
- **Why not one process per MFD?** Three gRPC clients, three Game.log readers and three key senders that can't see
  each other, three tray icons. One process is lighter and keeps the keys in order.
- **Why not threads per station?** Drawing one 768×1024 frame takes about 3.5 ms; three is about 10 ms, which fits
  in a 33 ms frame with room to spare. One thread keeps `Core` free of locks. If it ever doesn't fit, drawing (not the
  logic) can move to a thread per station, since each station's `Surface` is its own.

### 3.3 Later: a game-state service

As features grow, the per-station `LiveTelemetry` should become one shared **game state** made once per frame from
telemetry + Game.log + keybind presses, which every station reads. That's also the seam for a mock or replay source
(see §5.8), and for other displays (a phone, Stream Deck, SimHub) to read the same state over the local API.

---

## 4. Several MFDs

### 4.1 Finding and pairing the hardware

Each CarrierAce MFD shows up as two things that Windows doesn't link for us: a **HID game controller** (VID 4098,
PID BEE0, which also takes the button-light reports) and a **DisplayLink monitor** (768×1024). They have to be paired:
the buttons under a screen must belong to it.

**What the hardware turned out to be** (three MFDs tested on 2026-12-07):

- The three CarrierAce MFDs are **different USB products**, one per position: **L = 4098:BEE1**, **C = 4098:BEE0**,
  **R = 4098:BEE2**. They share the part number (0xBE0D), the 50-button layout, the brightness axis and the
  button-light command, and each has its own USB serial number.
- Each screen is a separate DisplayLink device (17E9:FF00, serial `WWIN…`) on its own USB path, not behind a hub
  shared with the buttons. Their container IDs don't match the buttons', so Windows offers no link between the two.
- The `\\.\DISPLAYn` names **change when a screen is replugged** (DISPLAY23 became DISPLAY27). Positions on the
  desktop don't.
- Each MFD sends a 14-byte report with ID 2 every 3 s that carries no buttons. It must be skipped, not read as
  "nothing pressed" (it caused a phantom press of whatever switch was held every 3 s).

So v0.2 pairs them **by role**, with overrides:

| | Automatic | Override (in that station's config.json) |
|---|---|---|
| Buttons | by role: L, C, R. On first start each MFD is given one (connected ones first) and it's saved as `device.role` | `device.role` (`L`/`C`/`R`, with `device.make` if two makes have it), `device.index` (0-based) or `device.path` (exact) |
| Screen | the Nth 768×1024 secondary monitor, left to right, then top to bottom | `display.monitor`: a device name like `\\.\DISPLAY3`, or an index |
| Button lights | the same HID device as the buttons | (follows the buttons) |

With the screens arranged in Windows the way they sit on the desk, L/C/R and left-to-right line up with no setup at
all. A station that has found its MFD keeps to that role for the rest of the session, so unplugging one MFD never
moves another. `SC-MFD.exe --list` prints every MFD controller with its role and path, and every MFD-sized screen
in the order "auto" uses.

Still to do in v0.3:

- **Identify** (tray → "Identify MFDs", and the first start with more than one MFD): every screen shows a big
  number; press any button on the MFD under "1", then "2", and so on. That writes `device.path` and `display.monitor`
  into each station's config. Ten seconds, no guessing.
- **Screens by serial**: pin each station's screen by its DisplayLink serial number instead of its position, so
  rearranging monitors in Windows can't swap two MFDs' pictures.
- (Ruled out: auto-pairing by USB container ID. The screen and the buttons are separate USB devices with different
  container IDs.)

### 4.2 What's per station and what's shared

| Per station | Shared |
|---|---|
| HID device, button mapping (`controls`), axes | Telemetry stream and schema |
| Screen, backlight, window, CRT animations | Game.log reader, zone, server |
| Button lights | Ship list, exec hangar |
| Panels, the 1/2/3 switch, profile pages, situations | Is the game running (power on/off together) |
| Page, popups, alerts drawn on its frame | Key sending (one queue) |
| state.json (brightness, glow, lights, backlight) | Update check, tray, Show on MFD (primary) |
| Sounds (volume per MFD) | Log file |

### 4.3 Roles

A station can have a **role** that picks good defaults and situation rules for it (v0.3).

Done in v0.2 as the **focus** (see the user guide): `general`, `flight`, `systems` or `combat` in a station's
`config.json`, given on first start by how many MFDs there are, picks its first ready-made panels. Situation rules
per role, the Utility role and shield faces are still to do.

| Role | Typical place | Default pages |
|---|---|---|
| **Flight** | left | HSI, flight data, IFCS modes, gear/VTOL/landing, quantum |
| **Systems** | centre | power, cautions, shields and hull, fuel, doors/lights |
| **Combat** | right | shield faces, weapons and preset, countermeasures, missile/HIT alerts, gimbal mode |
| **Utility** | anywhere | hangar timer, server, stopwatch, on-foot vitals, notes |
| **Free** | | whatever the panels say (v0.2 behaviour) |

### 4.4 Testing without hardware

`SC-MFD.exe --window --mfds 3` opens three preview windows side by side on the main monitor, each a full station with
its own `my-setup/mfdN` folder. Click the on-screen buttons, use the keyboard in the focused window, and watch shared
behaviour (power, alerts, ship changes) across all three.

---

### 4.5 Other WINCTRL panels

The same desk has more WINCTRL hardware, all on USB VID 4098. The MCDU (§4.6), the UFC + HUD panel (§4.7) and the ECAM
are driven since v0.2; the rest is the list to look into, roughly by value:

| Panel | USB id | What it has | Idea for Star Citizen |
|---|---|---|---|
| 32 MCDU (captain) | 4098:BB36 | a character screen, a keypad, line-select keys, backlight | a text page per situation: quantum route and fuel, contract notes, server and hangar times; line-select keys as buttons |
| 32 ECAM | 4098:BB70 | buttons with lights | done: caution lights on its key lamps (src/ecam.rs), keybinds on its keys; still to do, a press to go to that page on an MFD |
| 32 FCU + EFIS | 4098:BB10 / BC1D / BC1E / BA01 | segment glass, lamps, keys and knobs | written (src/fcu.rs) from rswilem/winctrl-xplane-plugin's notes, not yet checked on one: four numbers on its glass, one on each EFIS, states on the lamps, keybinds; off until switched on |
| CarrierAce UFC 2 + HUD panel | 4098:BBDE | small segment displays, buttons, lights | done (§4.7): a readout, five states, two counts, lights, keybinds |
| Orion Throttle Base II | 4098:BE62 | lights on the base | lights follow master mode or alerts |

Their buttons already reach the game as an ordinary joystick, so the work is the outputs: screens, segment
displays and lights. Each needs its HID output protocol worked out (community projects have done some of it for
flight sims), one device at a time, without ever writing blindly to a device that isn't confirmed.

**MOZA** makes panels of the same kinds. The FMP18's three displays (`Model` in src/config.rs) and the MA3F and MB7F
(src/moza.rs) are written from other projects' notes and wait for someone to try them. Still to do: the FMP18's button
lights and front panel, once somebody has worked out their commands; the MA3F's autopilot panel (EFCM), the same.

### 4.6 The MCDU (done, first version)

`src/mcdu.rs` (the device) and `src/mcdu_pages.rs` (what it shows), run by MFD 1. The protocol is cbass2404's
dcs-signal-converter notes, which came from WwDevicesDotnet; see THIRD-PARTY-NOTICES.md.

- **Wire.** One HID interface, 64-byte input and output reports. Lamps are SET_LEDX on report 0x02 (part 0xBB32),
  padded to 64. The screen is a 24x14 grid the panel draws from a font in RAM: on every attach the app replays
  SimAppPro's font upload (603 reports on 0xf0 plus one SET_LEDX) with its own glyphs in it, rendered from Consolas
  at 21x31 (large) and a smaller size on the same baseline, then declares the grid (format table: 2 fonts x 11
  colours x 11 backgrounds x first/last marker), then paints whole screens on 0xf2, at most one per 40 ms and only
  when the screen changed. Every outgoing report is checked: only 0xf0/0xf2 screen reports and SET_LEDX leave.
- **Keys.** Report 1, bytes 1-10, 74 keys (LSK 1L-6L, 1R-6R, the page keys, arrows, digits, letters, CLR). Read on
  their own handle and thread; a key can be bound to a Star Citizen keybind in `config.json` "mcdu"."keys", sent only
  while the game is in front, through the shared key sender.
- **Pages.** MENU, SHIP, FLIGHT, NAV, SYSTEMS, GAME, KEYS (see user-guide.md). Rebuilt four times a second; the panel is
  written only on change.
- **Latching.** The panel keeps its last screen and lamps with nothing connected, so the app blanks the screen and
  puts the indicators out on exit.

Next for the MCDU:

1. With PTU 5.0's `TriggerGameAction` (§3, §5), bind LSKs to game actions directly instead of keybinds, so nothing
   depends on the user's keyboard layout.
2. A scratchpad that does something: type a ship or a location, and the MCDU looks it up (ship list, hangar times).
3. Context pages: switch to NAV on a quantum spool, to SYSTEMS on a caution, back when it clears (like auto panels).
4. Contract and server pages from the game log (§6), and the exec hangar timer.
5. ~~The ECAM next to it~~ done: its key lamps are caution lights (the same SET_LEDX, part 0xBB70).

### 4.7 The UFC and HUD panel (done, first version)

`src/ufc.rs` (the device), `src/ufc_pages.rs` (what it shows) and `src/desk.rs` (runs both panels for MFD 1 and
answers the editor). The protocol and segment map are dcs-signal-converter's; see THIRD-PARTY-NOTICES.md.

- **Wire.** One USB device (UFC 2: PID BBDE; first UFC: BEDE), two parts on report 0x02: the UFC (0xBBD0 / 0xBED0)
  and the HUD panel (0xBE0E). Lamps are SET_LEDX: UFC 0 the key lights, UFC 1 the glass, HUD 1 its lights; each
  answers with an echo. The glass is a 96-byte segment buffer written with SET_LCDS (0x4c), four bytes at a time,
  not acknowledged; the app keeps a copy and sends only the groups that changed. Only 0x49 and 0x4c leave, and both
  last only until the panel is switched off.
- **Glass.** A character is a list of bit indices (assets/ufc/ufc1.json): scratchpad two 16-segment marks and seven
  7-segment digits, five option windows of four letters with a ":" cue, two COMM windows that show 1 to 20 in two
  cells (10-19 and 20 have their own spellings). Glyphs are looked up to fit the cell, upper case first.
  Checked on the UFC 2 (2026-12-08, `ufc::tests::segment_survey`): the bits no cell claims light nothing, so the
  glass has no corner pieces, and strokes without a bar at their end (A, N, R, T, L) look a little short. That's the
  glass, not the map.
- **Buttons.** Report 1, up to 128 buttons. Some read as held from the start, so the first report is the baseline and
  only changes count. A button bound in "ufc"."keys" (by number) sends its keybind while the game is in front.
- **What it shows.** Each window is a binding (section 11): one of the Star Citizen pack's choices, or the user's own
  expression over signals (`ufc_pages::Binding`). Rebuilt four times a second from `signals::star_citizen`.
- **Editor.** The Cockpit tab sends `mcdu:` / `ufc:` / `ecam:` / `fcu:` commands through the app mirror (enable, levels, page,
  scratchpad, options, COMM, bind); the app checks, saves `config.json` and applies them at once. It reads back
  the panels' state, the choices (including the power switches and IFCS modes the game reports) and the last key or
  button pressed, so a keybind can be added by pressing the button.

Next for the UFC:

1. ~~Name the UFC 2's buttons~~ (done 2026-12-08 with `ufc::tests::button_capture`: 54 buttons, table in hardware.md
   and `ufc_pages::BUTTONS`; the editor shows "A/P · button 20", name and number, since Star Citizen binds by number).
   The knobs are axes 0-5 and 7 of report 1 (bytes 17-32): 0 HUD symbology brightness, 1 black level, 2 balance,
   3 COMM 1 volume, 4 COMM 2 volume, 5 UFC brightness, 7 AOA indexer.
2. ~~Brightness by hand~~ (done 2026-12-08): every UFC/HUD knob has a job (`ufc_pages::KNOBS`, `"knobs"` in
   config.json; by default UFC BRT the glass, SYM BRT the backlights), read through `hid::Reader` and applied as it
   turns; MCDU BRT/DIM and knob levels are saved 2 s after the last change. A knob only counts once it moves, so a
   level set in the editor isn't undone at start. Each MFD follows the F/A-18's displays: the BRT
   knob (its one axis, used when config.json maps no axis) the screen, DAY/NGT a day or night range (night: a dimmer
   screen range, `brightness.night`, and a third of the button lights), CONT the glow; GAIN, the jet's video gain,
   steps the button lights, and SYM changes panels. The HUD's BLK LVL, BAL and AOA knobs have no Star Citizen
   equivalent and do nothing by default.
   Still to do: the HUD panel's one light following master mode.
3. Option windows that do something: a press toggles the state they show (with `TriggerGameAction`, §3).
4. The keypad as a scratchpad entry: type a number, then a key sends it (a channel, a waypoint, a power level).
5. ~~Choose what each window shows, from signals~~ (done 2026-12-08: phase 1 of section 11).

## 5. Features

### 5.1 Pages (now)

Menu, HSI, systems, ship page (16 widget kinds in three areas: ship, cautions, power, modes, flight, heading,
hydrogen, boost, location, zone and air, vitals, exec hangar, server, stopwatch, notes…), controller test,
calibration, button-mapping wizard.

### 5.2 New pages and widgets (by priority)

| P | Page / widget | Data | Why players want it |
|---|---|---|---|
| 1 | **Shields and hull** | PTU: shield faces, hull | The one thing dogfighters look at most. Faces drawn around a ship outline, DOWN in red. |
| 1 | **Countermeasures** (done) | weapons.countermeasures | Decoys and noise left, low warning. Every fight. |
| 1 | **Weapons** (done) | weapons[], preset, gimbals locked | Which guns are powered and ready, preset name, gimbal/fixed. |
| 1 | **Landing** (done, no animation yet) | gear, radar altitude, VSI, landed, prox assist, ATC | Gear state with transit animation, radar-altitude tape, VSI warning, an ATC button. |
| 2 | **Quantum** (fuel done) | QDRV caution, quantum fuel, master mode | Fuel, NAV/SCM, spool state, quantum button. |
| 2 | **On foot / EVA** | vitals, locomotion, environment | Oxygen countdown in EVA, temperature, radiation, heart rate. Comes up when you leave the seat. |
| 2 | **NAV/SCM** button state | PTU master mode | Shows the mode and whether it has spooled. |
| 3 | **Turret / gunner** | crew role, turret frame | A gunner's MFD that follows the seat. |
| 3 | **Mining / salvage** | operator mode actions, power | Mode buttons and the power juggling these jobs need. Capability data has to come from game data, not telemetry. |
| 3 | **Ship info** | ship list | Crew, cargo, size for the ship you're in. |

### 5.3 Situations

Already there: panels can switch by situation (in a ship, landed, quantum, on foot…). Next:

- Use telemetry **events** (enter/leave seat, spawn, death) as triggers instead of guessing from state.
- **Per-station** situation rules, so landing brings up the landing page on the Flight MFD only.
- **Return-to**: after a situation ends, go back to the page the player was on, not the default.
- **Hold**: a press-and-hold on a page button pins it, so a situation can't take it away mid-fight.

### 5.4 Buttons

A button can do one or more of:

- **Keybind** (now): keys, a combo or a hold, sent to the game.
- **Game action** (new, PTU 5.0+): `{"action": "v_master_mode_cycle"}`, sent with `TriggerGameAction`, with the
  keybind as the fallback when actions are off, the action isn't available in this seat, or the call fails.
- **Page** (now): go to a page, a popup, the next/previous panel.
- **App** (now): brightness, lights, stopwatch, profile.

New behaviours, all from the button's settings:

- **Live state**: a button names the telemetry field that shows its result (`state: "flight.state.gear"`); its
  label shows DOWN/UP/MOVING and its marker lights up. The voidput action→state map is a good starting list.
- **Guarded**: destructive actions (eject, self-destruct, power off, thrusters off, quantum engage) need two presses
  within 3 s or a 1 s hold, and the label shows ARMED in between. On by default for those actions.
- **Long press / double press**: a second action on the same button.
- **Shift layer**: hold one button to give every other button a second action (the CarrierAce has 20 OSBs plus
  rockers; a shift layer doubles that).
- **Confirm**: show what happened (OK, not available here, failed) for half a second on the button.

### 5.5 Alerts

Now: HIT and missile alerts flash the frame. Next:

- Rules for any caution or value (shield face down, CM below 5, hydrogen below 15%, oxygen below 60 s, radiation),
  each with a severity, a colour, a frame flash, a sound and a button-light flash.
- Alerts can be limited to stations (combat alerts on the Combat MFD only).
- A mute button, and quiet hours.

### 5.6 Look

- Themes: the current green CRT, plus amber, white/blue (Aegis), red night mode, and high-contrast and colour-blind
  palettes (cautions also use shape and text, never colour alone).
- Per-manufacturer theme that switches with the ship.
- Brightness that follows the game's day/night (planet-side darkness can be guessed from air density and time of day
  later; for now a button).

Done for FLY, SHIP and FIGHT: icons with short names, one look for each state of a button, the page picked by the
moment (parked, take-off, cruise, jump, travel, landing, on foot, under attack), and a line that says what happened and
why. A panel asks for one with `"view": "fly"`, `"ship"` or `"fight"`; without it, a panel is made of widgets. The game
doesn't give targets, power levels, ATC's answer or how far a part has moved, so those aren't shown.

### 5.7 Panel sharing

- Export and import panel packs (`.scmfd` = zip of panels + a manifest with the ship class and the keybind profile
  they expect).
- A "this pack needs these keybinds" check against the player's `actionmaps.xml`.

### 5.8 Developer and tester tools

- `--telemetry-schema` (done): print the schema of any build.
- **Record and replay** telemetry (`--record`, `--replay file`): test pages and alerts without the game, and file bug
  reports with a recording.
- **Mock source** with scripted situations (the editor preview already has 21).
- `--list` shows MFD controllers, their paths and screens (done in v0.2).

---

## 6. Configuration

### 6.1 Files

```
SC-MFD.exe
my-setup/                  station 1 (and everything shared)
  config.json              settings: telemetry, game log, sounds, display, device, controls…
  state.json               brightness, glow, lights, backlight, profile, recent ships
  panels/                  panels (the editor writes these)
  telemetry_schema.json    schema cache (shared)
  hangar_cache.json        exec hangar timings (shared)
  scmfd.log
  mfd2/                    station 2: its own config.json, state.json, panels/
  mfd3/                    station 3
```

### 6.2 How many MFDs

In `my-setup/config.json`:

```json
"mfds": { "count": 3 }
```

or `--mfds N` on the command line (which wins). The default is 1, so a v0.1 setup is unchanged. A station folder that
doesn't exist yet is made on first start with the same defaults as a fresh install.

Shared settings (telemetry, game log, hangar, ship list, updates, key timing) are read from station 1's config.json
only. Each station's own config.json holds its hardware (`device`, `display`), button mapping (`controls`), look,
sounds and panels.

### 6.3 Station hardware settings

```json
"device":  { "vid": "4098", "pid": "BEE0", "index": 1, "path": "" },
"display": { "monitor": "auto" }
```

- `device.index`: which MFD controller, 0-based, when there are several. Defaults to the station's own number.
- `device.path`: an exact HID path from `--list`. Wins over `index`. Written by the Identify wizard (v0.3).
- `display.monitor`: `"auto"` (the Nth MFD-sized screen), a device name (`\\.\DISPLAY3`) or a monitor index.

### 6.4 Editing

`SC-MFD.exe --editor --mfd 2` edits station 2's panels (the same as `--folder my-setup/mfd2`). v0.3: one editor
with a station picker, a preview of all MFDs side by side, and copying panels between stations.

### 6.5 Rules

- Every setting has a default; a missing or broken file never stops the app, it says what's wrong and uses defaults.
- The app never rewrites a file the player is editing; the editor writes atomically.
- Old files keep working: every format change reads the old shape.

---

## 7. Usability

### 7.1 First start

1. Finds the MFDs and screens, shows "MFD 1", "MFD 2", … on each, and asks for a press on each (Identify, v0.3).
2. Maps the buttons with the wizard if the MFD isn't a known CarrierAce layout.
3. Checks telemetry: is the environment variable set, is USER.cfg set (PTU), has Game.log seen the service? Shows
   the exact fix on the MFD, with a button to copy it.
4. Offers start with Windows.

### 7.2 In game

- Never takes focus, never shows over the game's window, never beeps unless asked.
- One button press = one result; a press that did nothing says why on the MFD ("not in a seat", "telemetry off").
- When telemetry drops, widgets dim and a small TLM badge shows; buttons keep working on keybinds.
- Situations change pages, but a page the player chose stays until they leave it (or it's pinned).

### 7.3 VR and cockpit builders

- Big type sizes, no thin lines, glow tuned for passthrough cameras.
- Button lights and backlight follow the room (one brightness control for all MFDs, plus a per-MFD trim).
- Screen-off when the game closes, with a quick wake on any press.

### 7.4 Accessibility

- Colour-blind palettes; cautions use text and shape too.
- Sounds optional and adjustable; alerts can be visual only.
- Guarded actions never depend on quick double presses for players who can't do them: a hold works too.

---

## 8. Roadmap

| Version | Goal | Contents |
|---|---|---|
| **0.1** (done) | First version | One MFD, one 5 MB exe, editor with live preview. |
| **0.2** (this) | Several MFDs, GPLv3 | Stations, shared services, one loop, `mfds.count` / `--mfds`, per-station folders, device/screen index and path, `--list` showing MFD controllers and screens, `--window --mfds N`, `--editor --mfd N`, per-device button lights. This document. |
| **0.3** | Pairing and roles | Identify wizard, remembered pairing, container-ID auto-pairing if the hardware allows, station roles, per-station tray submenu, editor station picker, Show on MFD for any station. |
| **0.4** | 5.0 telemetry | Done: passphrase, shields and hull, NAV/SCM, quantum jump, contract, location, setup checker. Still to do: events as situation triggers, record/replay. |
| **0.5** | Game actions | `TriggerGameAction` buttons with keybind fallback, live state on buttons, guarded actions, confirm on the button. |
| **0.6** | Alerts and looks | Alert rules, themes, manufacturer themes, colour-blind palettes. |
| **0.7** | Sharing | Panel packs, keybind check against actionmaps.xml. |
| **1.0** | Release | Installer-free zip, signed exe, docs, tested on 1 to 4 MFDs on LIVE and PTU. |

---

## 9. Hardware test plan

First run, 2026-12-07, three MFDs:

| Step | Result |
|---|---|
| 1. `--list` | Pass, after recognising the L/C/R product ids: three controllers, three screens, in the same left-to-right order |
| 2. Start with three MFDs | Pass, after fixing the fullscreen window being destroyed as soon as it opened (a v0.1 bug: `--window` never ran that code). Each screen shows its own MFD's page; 41 MB for all three |
| Phantom presses | Fixed: the 3-second status report (ID 2) was being read as "every button released" |
| 3–8 | Waiting for button and light tests by hand |
| 9. Container IDs | Different for screen and buttons: auto-pairing by container is ruled out |
| 10. Display names | Change on replug: pairing must not rely on them |

The plan:

**Setup check**

1. `SC-MFD.exe --list`: three MFD controllers (index 0, 1, 2 with their paths) and three 768×1024 screens. Note
   which physical MFD is which index; if the order doesn't match left-to-right, set `device.index` or `device.path`
   per station.
2. With `"mfds": {"count": 3}`, start `SC-MFD.exe`. Each screen shows its own menu. `scmfd.log` names the screen and
   controller each station took.

**Per station**

3. Press every button on each MFD: only that MFD reacts (TEST page).
4. Button lights: change the lights level on MFD 2 only; only MFD 2's lights change.
5. Backlight and screen power: set brightness on each; turn the game on and off, all three follow.
6. Unplug MFD 2: MFD 1 and 3 keep working, MFD 2's station waits; plug it back, it comes back on the same screen
   (v0.2: only if the order didn't change — note what happens, it decides how urgent §4.1's remembered pairing is).

**Shared**

7. Press keybind buttons on two MFDs at the same moment, many times: every key combo arrives whole in a text
   editor focused instead of the game (with the "only when the game is focused" setting off).
8. In game: ship change updates all three; HIT alert flashes the configured MFDs; telemetry off dims all three.

**Pairing research (for v0.3)**

9. For each MFD, read the container ID of its HID device and of its DisplayLink monitor (Device Manager → Details →
   Container ID). If each pair matches, auto-pairing works and the Identify wizard is only a fallback.
10. Check whether the DisplayLink screens keep their `\\.\DISPLAYn` names across reboots and replugs.

**Performance**

11. Three MFDs at 30 fps: CPU, memory, frame time (`cargo test --release frame_time -- --ignored --nocapture` gives
    the single-MFD number to compare).

---

## 10. Risks

| Risk | Effect | What we do |
|---|---|---|
| CIG changes or removes the telemetry API | Widgets lose data | Schema read from the exe each build; keybinds and Game.log still work; clear "telemetry unavailable" state. |
| Trigger actions stay PTU-only or are restricted | No keyless buttons | Keybind fallback is always there. |
| Anti-cheat views SendInput or gRPC use badly | Ban risk | Only the game's own switches and plain keyboard input; no memory access; documented. |
| DisplayLink driver or Windows reorders monitors | Wrong screen per station | Pair by device name, Identify wizard, container ID. |
| Identical HID devices have no serial number | Order shifts on replug | Pair by path (USB port), remembered pairing. |
| Three MFDs push frame time up | Lower fps | Draw only what's due; move drawing to threads if needed (§3.2). |
| A key combo from two MFDs interleaves | Wrong input in game | One shared key queue behind a mutex. |

---

## 11. Modular design: signals, bindings, drivers (started 2026-12-08)

Today every display reads Star Citizen's fields in code (each MFD widget, each UFC choice, each MCDU page). The aim:
anyone can choose what each panel shows and what each control does, from the editor, and the same app can drive the
panels for other games. Four layers:

1. **Sources publish signals.** A signal is a named value: a number, on/off, or text, with no unit conversion left to
   the display (`ship.speed` 212, `ship.gear` "DEPLOYED", `power.SHLD` on, `time.local` "14:05"). A signal the source
   doesn't know right now is missing, not zero. Star Citizen is one source (telemetry, Game.log, hangar). Others to
   come: a generic one that takes JSON over UDP or WebSocket from any game or tool, then per-game ones (Elite
   Dangerous' Status.json, DCS-BIOS, SimConnect).
2. **Bindings say what shows where:** a small expression over signals, plus the device's own text where it has some.
   UFC scratchpad `{"label": "SP", "value": "round(ship.speed)"}`; option window `{"text": "GEAR", "lit":
   "ship.gear == \"DEPLOYED\""}`; COMM `{"value": "cautions"}`. The expression language is our own, small and safe
   (no loops, no files): numbers, text, on/off, arithmetic, comparisons (text compared without case), `and`/`or`/`not`,
   `x ?? y` for a missing value, and functions (`round`, `abs`, `min`, `max`, `clamp`, `if`, `pad`, `mmss`, `upper`,
   `left`). Names may have dots. Built-in choices (today's presets) are bindings too, so nothing set up is lost.
3. **Drivers know only the hardware**, and declare what it can show and send: the UFC's 2 letters + 7 digits, five
   4-letter windows with a cue, two 0-20 windows, 3 lights, 54 buttons, 7 knobs; the MCDU's 24x14 colour grid and 74
   keys; the MFD's 768x1024 screen, 20 OSBs, rockers and knob. The editor checks a binding fits. Device protocols stay
   in reviewed code: config chooses content, never what's written to a device.
4. **Actions say what inputs do:** a keybind (now), a page, a brightness (now), later a Star Citizen game action or a
   virtual joystick button.

**Game packs: support for a game is something the community ships, using it is not.** People who configure their
panels shouldn't need to write an expression or know a signal's name, and the editor should speak the game's
language. So everything game specific lives in a pack, and the app and the drivers stay the same for every game:

- **the source**: how the data gets in. Either one built into the app (Star Citizen's, reviewed code), or a small
  bridge program the pack's authors write in any language, which sends signals to the app as JSON over UDP or
  WebSocket. The app never loads code from a pack, so a pack can't harm a PC or a device.
- **the signal list**: each signal's name, a plain title, its unit and group ("Speed, m/s" under Flight), so the
  editor shows words, not `ship.speed`.
- **the choices**: ready-made bindings with the game's names (the UFC's "Landing gear down" lights GEAR), the
  defaults for a new setup, and later MCDU pages, MFD layouts and keybind names.
- **the editor's words**: the pack's title and its groups shape what the editor shows; a choice is picked from a list.
  Writing your own binding stays there for those who want it, under "Custom".

A pack is one JSON file (plus its bridge, if it has one) dropped in the `games` folder; Star Citizen's is built in
(`assets/games/star-citizen.json`). The app checks a pack when it loads it and says in the editor what's wrong with
it, rather than failing.

A **profile per game** (later) holds a pack's choices as the user set them, switches when that game is in front, and
can be exported and shared.

Phases, each usable on its own:

1. **Signals and UFC bindings** (done 2026-12-08): `src/signals.rs` publishes Star Citizen data as signals, `src/expr.rs`
   evaluates bindings, `src/games.rs` reads the Star Citizen pack (its signal list and UFC choices, which were code
   before), every UFC window takes "one of the pack's choices or your own binding", and the editor's UFC section
   edits them with a live preview and the list of signals.
2. **MCDU pages and generic MFD widgets** bound to signals: a page editor on the 24x14 grid with LSK actions; MFD
   value, bar/gauge, lamp and text-row widgets beside the rich Star Citizen ones.
3. **The generic JSON source, packs from the `games` folder, and one more game**, to prove the split: a pack
   written without touching the app's code.
4. **Profiles per game**: auto-switching, import and export. The name may change once it isn't only Star Citizen.

## Sources

- Schema: names, types and numbers from the [5.0 SDK](https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/telemetry/), in `--telemetry-schema`'s own format ([telemetry-schema-live.proto](telemetry-schema-live.proto)).
- PTU 5.0 behaviour, switches, trigger actions and data gotchas: [voidput/sc-telemetry](https://github.com/voidput/sc-telemetry) (API spec and triggerable-actions list, verified there on PTU 5.0.202, 2026-11-21).
- Other community work: [SpartanWolf723/sc-telemetry-api](https://github.com/SpartanWolf723/sc-telemetry-api), [Purzifal/sc_make_proto](https://github.com/Purzifal/sc_make_proto), [beko.famkos.net](https://beko.famkos.net/2026/12/01/making-use-of-starcitizen-ship-telemetry-api/).
