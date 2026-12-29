# User guide

Everything about setting up and using SC MFD. For the hardware details (USB ids, button numbers), see
[hardware.md](hardware.md).

- [Install and run](#install-and-run)
- [The editor (configuration page)](#the-editor-configuration-page)
- [Several MFDs](#several-mfds)
- [Brightness and lights](#brightness-and-lights)
- [The MCDU](#the-mcdu)
- [The UFC and HUD panel](#the-ufc-and-hud-panel)
- [MOZA panels](#moza-panels)
- [Star Citizen telemetry](#star-citizen-telemetry)
- [Command line](#command-line)
- [Where things are kept](#where-things-are-kept)
- [When something doesn't work](#when-something-doesnt-work)

## Install and run

1. Download `SC-MFD-<version>-win64.zip` from the project's GitHub **Releases** page and unzip it into a folder of
   its own (for example `C:\Games\SC-MFD`).
2. Run `SC-MFD.exe`. It goes fullscreen on each MFD's screen and puts an icon in the system tray (bottom right, next
   to the clock; it may be under the `^` arrow).
3. The first time, it walks you through mapping the MFD's buttons. You can run that again from the MFD's MENU page,
   or with `SC-MFD.exe --map`.

There's nothing to install: no runtime, no driver beyond Windows' own. To remove it, delete the folder.

The screens turn on with Star Citizen and off a minute after it closes (press any MFD button to wake them).
"Start with Windows" is in the editor's Settings tab.

## The editor (configuration page)

Everything is set up in the **editor**, a page that opens in your web browser. To open it, do one of these:

- **Tray icon**: click the SC MFD icon in the system tray, then **Open the editor (panels and settings)**.
- **On the MFD**: press MENU, then **EDITOR**.
- **Command line**: run `SC-MFD.exe --editor` (add `--mfd 2` to edit MFD 2's panels).

It opens in your default browser at an address like `http://127.0.0.1:53429/#...`. The part after `#` is a key that
changes each time the editor starts, so an old bookmark won't work: open it again from the tray instead. The editor
only listens on your own PC (127.0.0.1); other computers and other websites can't reach it.

If no browser opens (or you want to open it in another one), run `SC-MFD.exe --editor --no-browser`: it prints the
address, key included, to paste into a browser.

What's on its tabs:

| Tab | What you set there |
|---|---|
| Panels | your panels (a panel = what each of the 20 buttons does and shows), the 1/2/3 switch, and backups |
| Button | the selected button: its action, its label, its keybind |
| Keys | what every button on the panel sends, to check against your keybinds in Star Citizen |
| Widgets, Style, Colors | what the middle shows (FLY, SHIP, FIGHT, or widgets you arrange), the fonts, the colours |
| Groups | which buttons belong together, on each side |
| Cockpit | the MCDU, the UFC + HUD panel, the ECAM and the FCU + EFIS, drawn as they are now: what they show, their lights, knobs and keybinds |
| Settings | setup checks (telemetry, keys), screens, power, sounds, start with Windows |

The preview on the left is the real thing: the same drawing code as the MFD. **Show on MFD** puts what you're editing
on the real screen while you work. Panel changes are saved with **Save**; the Cockpit and Settings tabs save as
you change them.

On the **Cockpit** tab the preview is the MCDU, the UFC and the HUD panel themselves, showing what's on them right
now (the MCDU's screen and lamps, the UFC's glass). Click a key to give it a keybind, a window to choose what it shows,
or a knob to give it a job; keys with a keybind are blue, and the last key you pressed has an orange outline.

### Ready-made panels

The **Panels** tab can add a ready-made panel, set out for one job:

| Panel | For | Buttons | Its pages |
|---|---|---|---|
| FLY | flying | ATC, NAV, jump, dock, gear, VTOL, wings, lights, night vision | height and gear, flight, jump; where you are, on foot |
| SHIP | the ship | power to guns, engines and shields (three per side), flight ready, all power, doors, lock, a timer | systems, cold start; you, on foot |
| FIGHT | a fight | decoy, noise, gimbals, staggered fire, turrets 1 to 3 | guns, shields and countermeasures; the exec hangar's timer when there's no fight |
| MIXED | everything, on widgets | the usual set | widgets you arrange yourself |

ACCEPT, MENU, EJECT and REPAIR are in the same places on the first three.

Button 16 is REPAIR on all of them: Star Citizen reads that button itself on every panel. Some keys (NAV, JUMP,
DECOY, NOISE, GIMBAL) come without a keybind, as Star Citizen's defaults for them have moved between versions: press the button
in the editor and record yours.

### FLY, SHIP and FIGHT

These three choose what to show by themselves. The page changes about two seconds after the ship's situation does, and
right away in an attack:

| When | FLY | SHIP | FIGHT |
|---|---|---|---|
| parked | height and gear | cold start: what to switch on next, until the engines are on | exec hangar |
| taking off or landing | height and gear | systems | guns |
| flying | speed, heading, altitude, where you're going | systems | guns |
| lining up a jump, jumping | the jump, step by step | systems | guns off, as NAV mode has it |
| hit, or a missile coming | flight, marked UNDER ATTACK | systems | guns, shields side by side, decoys left |
| on foot | where you are and your contract | air, health, food, water | exec hangar |

**SYM** turns the page yourself, if the panel is the only one on its switch position. It stays there until SYM brings
it back round to the page it would have picked.

**The line at the bottom** says what happened, and why. White is news ("GEAR UP, confirmed by the ship"), amber needs
your attention, red needs you now, and red lines name the button to press. When you press a button whose state the
game reports, the line waits for the ship: with nothing after 4 seconds, it says NO ANSWER.

**A button** looks like what it's doing:

| Look | Meaning |
|---|---|
| white icon | ready |
| grey icon | off, or it has no key yet |
| blue tile | on |
| dashed blue tile | moving, or waiting for the ship |
| white tile | press this one next |
| amber or red tile | a warning, or a second press sends it |
| faint icon, no name | not available now, as on foot |

**The corners** are always the same: the mode at the top left, the clock and the telemetry link at the top right, the
panel's name at the bottom left, and at the bottom right one number from another MFD's job (FLY shows the shields).

To arrange the middle yourself, open **Widgets** and set **The middle shows** to widgets. The same list turns any panel
into FLY, SHIP or FIGHT.

## Several MFDs

One app runs up to eight MFDs. Set how many in `my-setup/config.json`:

```json
"mfds": { "count": 3 }
```

MFD 1 uses `my-setup` itself. MFD 2 and up each get a folder of their own (`my-setup/mfd2`, `mfd3`...), made on first
start, with their own settings, panels, button mapping and brightness. Telemetry, Game.log, the exec hangar, the ship
list and key sending are shared, so there's one of each however many MFDs there are, and key combos from different MFDs
never get mixed up. MFD 1 has the tray icon.

The CarrierAce MFD comes as a left, a centre and a right part, each with its own USB id. With all three, MFD 1 is the
left one, MFD 2 the centre and MFD 3 the right; the first start saves that as `device.role` in each MFD's
`config.json`, so it stays the same even if one is unplugged. Screens are given out left to right as Windows arranges
them (Settings > System > Display), so arrange them there the way they sit on your desk.

To pair them differently, run `SC-MFD.exe --list` and set it in that MFD's own `config.json`:

```
"device":  { "role": "R" }                   (or "index": 2, or "path": "\\\\?\\hid#vid_4098&pid_bee2#...")
"display": { "monitor": "\\\\.\\DISPLAY4" }    (best left at "auto": Windows renumbers screens when they're replugged)
```

With both CarrierAce MFDs and an FMP18, two can have the same role. Add `"make": "WINCTRL"` or `"make": "MOZA"` next to
it to say which one is meant. The app does that itself the first time it gives them their roles.

### What each MFD shows first

A new MFD gets a **focus** that picks its first panels (on the 1/2/3 switch):

| MFDs | Left (MFD 1) | Centre (MFD 2) | Right (MFD 3) |
|---|---|---|---|
| one | FLY, SHIP, FIGHT | | |
| three | FLY, SHIP, FIGHT | SHIP, FLY, FIGHT | FIGHT, FLY, SHIP |

With two, MFD 1 starts on FLY and MFD 2 on SHIP; past three, the others start like a single MFD. The focus is saved as
`"focus"` (`general`, `flight`, `systems` or `combat`) in that MFD's `config.json` and only used the first time, before
its panels exist: an MFD you've already set up keeps its panels, and can add the others from the Panels tab.

Not done yet (see [DESIGN.md](DESIGN.md)): a tray menu for MFD 2 and up, and Show on MFD for any MFD but the first.

## Brightness and lights

The controls are laid out as on the F/A-18's displays, so they do what a Hornet pilot expects. On each MFD:

| Control | Does |
|---|---|
| BRT knob | the screen's brightness (as the DDI's BRT knob) |
| DAY / NGT | day or night: at NGT the screen uses a dimmer range and the button lights drop to a third |
| CONT | the glow (the jet's contrast) |
| SYM | the previous / next panel, or page of FLY, SHIP and FIGHT (the jet's symbology brightness; Star Citizen has none) |
| GAIN | the button lights, a step a press, held to keep going (the jet's video gain; Star Citizen has none) |

**Button lights** follow the same rules on every MFD: your level (50% by default), dimmed to the lowest step while
Star Citizen isn't the window in front, and off while the MFDs are powered down. When you change the level (GAIN, a
knob, the editor), the lights show it for 3 seconds even with the game in the background.

If SimAppPro is running it may also set an MFD's backlight; whichever wrote last wins, so close SimAppPro (or leave the
MFDs' lights alone in it) if one MFD doesn't follow the others.

A UFC or HUD knob can also be given every MFD's screens or button lights (see [the UFC](#the-ufc-and-hud-panel)).
Levels set by hand are kept when the app restarts.

## The MCDU

A WinWing (WINCTRL) 32 MCDU, under any of its names (CAPTAIN, OBSERVER, CO-PILOT), is found by itself. The app sends
it a font (the panel keeps none across a power cycle), then shows Star Citizen pages on its 24x14 screen, Airbus
style: a small label above a value beside each line select key.

| Key | Page |
|---|---|
| MCDU MENU | the menu (LSKs pick a page) |
| INIT | SHIP: name, role, gear, doors, lights, VTOL, hydrogen, quantum fuel, health, hull, shields |
| PROG, PERF | FLIGHT: speed, boost, altitude, radar altitude, VSI, heading, G, landed, IFCS modes, quantum |
| FPLN, DIR, RAD NAV | NAV: waypoint, bearing, range, time to go, ground speed, outside temperature, air, where you are |
| DATA, FUEL PRED | SYSTEMS: every power switch and caution light the game reports (LEFT/RIGHT for more) |
| ATC COMM, AIRPORT | GAME: Star Citizen running, telemetry link, which window keys go to, local time |
| UP / DOWN | the next / previous page; LSK 6L goes back to the menu |
| BRT / DIM | screen brightness (kept when the app restarts) |

Its lamps: RDY with live telemetry, FAIL on a major caution, FM with a waypoint set, IND during a quantum jump,
STATUS while the game runs, MENU on the menu.

Any key can send a Star Citizen keybind instead (only while the game is the window in front). Set them on the
editor's **Cockpit** tab: press the key on the MCDU to choose it, then record the keybind. Or in `config.json`:

```
"mcdu": {
  "enabled": true, "page": "menu", "brightness": 90, "key_lights": 60, "indicators": 80,
  "keys": { "N": "n", "L": "l", "LSK1R": "lalt+n", "B": "b" }
}
```

When the app closes, the MCDU's screen is cleared and its indicators put out (the panel would otherwise keep showing
the last page).

## The UFC and HUD panel

The WinWing CarrierAce UFC 2 (or the first UFC) with its HUD control panel is found by itself too. Its glass is a
segment display, so it shows short things. Each window is set on the editor's **Cockpit** tab:

- **Scratchpad**: two letters and a number. SP speed, AL altitude, RA radar altitude, VS vertical speed, HD heading,
  H2 hydrogen, QT quantum fuel, RG range to the waypoint, TT time to go, G, HP health, CL the PC's clock, or CM
  decoys and noise left (12-06).
- **Five option windows**: four letters each, with the ":" lit while that state is on: GEAR, LITE, DOOR, LOCK, QNTM,
  LAND, VTOL, BST, WYPT, LAMP, STGR, GMBL (gimbals locked), GUNS (every powered gun ready), LINK (telemetry), GAME,
  FRNT, or any power switch or IFCS mode the game reports.
- **COMM 1 and 2**: a count from 0 to 20: caution or warning lights, hydrogen or quantum fuel (in 5% steps, so 20 is
  full), G, decoys or noise left, guns ready, MFD 1's page, or how many MFDs are connected.
- **Lights**: the glass backlight, the UFC's key lights and the HUD panel's lights, each 0 to 100%.
- **Knobs**: the UFC BRT knob sets the glass brightness, as in the jet, and the HUD SYM BRT knob the UFC and HUD
  backlights. BLK LVL, BAL and AOA (the HUD video's black level and balance, and the AOA indexer lights) and the COMM
  volumes do nothing unless given a job. Any knob can set any of those, the MCDU's screen or key lights, or every
  MFD's screen or button lights. A level set by knob is kept; one set in the editor stays until the knob is next
  turned. All the way down is off.
- **Buttons**: any button can send a Star Citizen keybind (only while the game is in front). The tab shows the last
  button you pressed, with its name and number. The UFC is also an ordinary game controller, so you can bind its
  buttons in Star Citizen instead, by the numbers in [hardware.md](hardware.md); don't do both for one button.

The same settings in `config.json` (the tab writes this for you):

```json
"ufc": {
  "enabled": true, "brightness": 80, "key_lights": 60, "hud_lights": 60,
  "scratchpad": "speed", "options": ["gear", "lights", "doors", "quantum", "link"],
  "comm1": "cautions", "comm2": "warnings", "keys": { "20": "lalt+n" }
}
```

The glass is cleared when the app closes; the backlights stay as they were.

### The ECAM

The WinWing 32 ECAM control panel is found by itself too, and set in its own section of the same tab. Out of the box
its key lamps are a caution panel for Star Citizen:

| Lamp | Lit when |
|---|---|
| ENG, BLEED, PRESS, ELEC, HYD | the thrusters, coolers, shields, power or weapons caution light is on |
| APU, COND, F/CTL, STS | the quantum drive, radar, proximity or missile caution light is on |
| FUEL | hydrogen is under 20% |
| DOOR, WHEEL | the doors are open, the gear is down |
| CLR (left), CLR (right) | any warning light, any caution light |

Each lamp can follow any other choice (the UFC option windows' states, quantum fuel low, a weapon without power) or a
test of your own. Any of its 22 keys, the four blank ones included, can send a keybind; they're also an ordinary game
controller, so you can bind them in Star Citizen instead. The key lamps go out when the app closes; the backlight stays.

```json
"ecam": { "enabled": true, "backlight": 60, "lamp_level": 80, "lamps": { "FUEL": "quantum_low" }, "keys": { "16": "lalt+n" } }
```

### The FCU and EFIS

The WinWing 32 FCU, with one or both EFIS panels plugged into it, is found by itself too. It's **off until you switch
it on** in its section of the Cockpit tab: its glass and lamps follow notes on the protocol and haven't been checked
on a real FCU yet. Out of the box:

| Where | Shows |
|---|---|
| SPD, HDG, ALT, V/S windows | speed (m/s), heading, altitude (m) and vertical speed (m/s, with its sign) |
| Left and right EFIS windows | quantum fuel and hydrogen, % |
| LOC, AP1, AP2, A/THR, EXPED, APPR | quantum travel, IFCS coupled, ESP, speed limiter, boost, gear down |
| Each EFIS's FD, LS, CSTR, WPT, VOR.D, NDB, ARPT | gimbals locked, lights, staggered fire, a waypoint set, doors open, doors locked, landed |

Each window can show any of the UFC scratchpad's numbers or one of your own; each lamp any state the UFC options and
ECAM lamps offer, or a test of your own. Past 999 m/s the SPD window shows km/s with its dot, and past 99,999 m ALT
shows km. Any key, knob turn or knob push/pull can send a keybind (the tab names each one as you press it); they're
also an ordinary game controller. When the app closes, the glass is blanked and the lamps go out.

```json
"fcu": { "enabled": true, "backlight": 60, "brightness": 80, "lamp_level": 80, "spd": "speed", "baro_l": "quantum_fuel",
         "lamps": { "AP1": "ifcs:CPLD", "L_FD": "gimbals" }, "keys": { "17": "lalt+n" } }
```

Lamp names: `LOC`, `AP1`, `AP2`, `ATHR`, `EXPED`, `APPR`, then `L_` or `R_` with `FD`, `LS`, `CSTR`, `WPT`, `VORD`,
`NDB`, `ARPT`. Windows: `spd`, `hdg`, `alt`, `vs`, `baro_l`, `baro_r`.

### Your own windows

Any window can show something of your own instead of a ready-made choice. Choose **Your own...** in its list (it
starts from what the window showed) and write what it shows from the game's **signals**: named values such as
`ship.speed`, `ship.gear`, `power.SHLD` or `time.local`. The tab lists every signal with its value now (click a name to
copy it), shows what each window shows as you change it, and says what's wrong with a binding it can't read or a
signal name it doesn't know.

| Window | You write | Example |
|---|---|---|
| Scratchpad | its two letters, and what it shows | `TT` and `mmss(nav.time_to_go)` |
| Option window | its four letters, and when its ":" lights | `SHLD` and `power.SHLD and not power.WPN` |
| COMM window | a count from 0 to 20 | `cautions + warnings` |

How bindings are written:

- Signals by name; text in quotes: `ship.gear == "DEPLOYED"` (text compares without caring about capitals).
- Arithmetic `+ - * / %`, comparisons `== != < > <= >=`, and `and`, `or`, `not`.
- A signal the game isn't sending right now is *missing*: a window that reads one shows `-`, and a light stays off.
  `x ?? y` gives `y` when `x` is missing; `has(x)` is on while `x` isn't missing.
- Functions: `round(x)` or `round(x, 1)`, `floor`, `ceil`, `abs`, `min(a, b, ...)`, `max`, `clamp(x, low, high)`,
  `if(test, then, else)`, `has(x)`, `pad(x, 4)`, `mmss(seconds)`, `upper`, `lower`, `left(text, 4)`,
  `right(text, 4)`, `text(x)`, `num(text)`, `len(text)`.

In `config.json` a window of your own is kept as `{"label": "TT", "value": "mmss(nav.time_to_go)"}` for the
scratchpad, `{"text": "SHLD", "lit": "power.SHLD"}` for an option window (with an optional `"value"` for its
letters), and `{"value": "cautions"}` for a COMM window. A ready-made choice is kept by its name (`"speed"`).

The ready-made choices and the signals' names and titles come from Star Citizen's **game pack**
(`assets/games/star-citizen.json`), not from the app's code; see [DESIGN.md](DESIGN.md), section 11.

## MOZA panels

**None of this has been tried on a real MOZA panel yet.** It was written from what other projects found out (see
[hardware.md](hardware.md#moza-panels)). We're looking for testers: [what to try](../README.md#moza-testers-wanted). If
something is off, please open an issue with `my-setup/scmfd.log` from a run
with `SC-MFD.exe -v`: it lists every button by its number.

### The FMP18

Its left and right DDI and its AMPCD each work as an MFD, with FLY, SHIP and FIGHT, your keybinds and the editor. Set
`"mfds": { "count": 3 }` for all three (see [Several MFDs](#several-mfds)): MFD 1 is the left DDI, MFD 2 the AMPCD and
MFD 3 the right DDI. Windows can't tell the two DDIs apart, so if they come out the wrong way round, swap `"role": "L"`
and `"R"` in MFD 1's and MFD 3's `config.json`. If only one is plugged in, it counts as the left one until the other
is there too. In Windows' display settings, put the three 800x800 screens side by side in the same order.

The app already has a number for every button, from another user's setup. If a button does the wrong thing, choose MAP in
MENU, or start the app once with `SC-MFD.exe --map`: it then asks for each button and knob in turn. If the labels don't
line up with the buttons, use CAL in MENU.

| DDI | AMPCD | Does |
|---|---|---|
| OFF / NIGHT / DAY knob | DAY / NGT rocker, OFF on the BRT knob | off, night, day |
| BRT knob | BRT knob | the screen's brightness |
| CONT knob, turned | SYM rocker | the previous / next panel, or page of FLY, SHIP and FIGHT |
| CONT knob, pushed | GAIN rocker | the next position (the CarrierAce MFD's 1/2/3 switch); GAIN down goes back |
| | CONT rocker | the glow |

What's different from a CarrierAce MFD:

- It has no black buttons between the green ones. Those on a panel move to free green ones: SHIP gets WEAPONS,
  THRUSTERS and SHIELDS on a side each, with their + and -. If a panel has more than fit (MIXED does), its name comes up
  with how many were left out, and the log says which. The editor still shows and edits the panel as it's saved, with
  its black buttons.
- **Its button lights aren't used**: nobody has published how they work, and the app doesn't send guesses to a panel.
- When an MFD powers down, its screen goes black, but isn't switched off.
- The front panel's own keys and knobs aren't used. Star Citizen sees them as a joystick.

### The MA3F and MB7F

With no WINCTRL MCDU connected, a MOZA CDU gets [the same pages](#the-mcdu). **Close MOZA Cockpit first**: only one
program can use the panel's port, and the editor's Cockpit tab says so if it's taken. Our pages come up about 5 seconds
after it's found.

The MA3F has the MCDU's own keys. On the MB7F each key does what its nearest Airbus key does, and goes by that name in
the editor and in `config.json`:

| MB7F | Counts as | | MB7F | Counts as |
|---|---|---|---|---|
| INIT REF | INIT | | HOLD | ATC COMM |
| RTE | FPLN | | PROG | PROG |
| CLB | PERF | | N1 LIMIT | DATA |
| CRZ | SEC FPLN | | FIX | RAD NAV |
| DES | FUEL PRED | | PREV / NEXT PAGE | LEFT / RIGHT |
| MENU | MCDU MENU | | EXEC | DOWN (the next page) |
| LEGS | DIR | | DEL | OVFY |
| DEP ARR | AIRPORT | | | |

Its lamps: FAIL as on the MCDU, MSG with a waypoint set, EXEC during a quantum jump.

These panels keep their brightness when they're switched off, so the app notes what it was and puts it back when it
closes, along with the panel's own pages, even if the panel was unplugged in between. If the app is ended by force, set the
brightness again in MOZA Cockpit.

## Star Citizen telemetry

Star Citizen 5.0 can send its data to programs on your own PC. It's off until you switch it on:

1. In the game, open **Options > Comms, FOIP, VR & Head Tracking**.
2. Set **Game Telemetry** to **Yes**, and leave **Local Services Access** on **Local Only**.
3. Apply. That's all: the game makes a passphrase, and the app finds it by itself in the game's settings on your PC.

The editor's Settings tab says whether data is arriving, and what's wrong if it isn't:

| It says | What to do |
|---|---|
| Its telemetry is off | the steps above |
| The passphrase wasn't found | copy it from the same page of the game's options to `config.json`: `"telemetry": {"passphrase": "..."}` |
| The game didn't accept it (nor any other install's) | if you've just pressed Regenerate, apply the game's settings; if there's one in `config.json`, fix it or clear it |

The app only reads. It never uses the game's telemetry actions, so you can leave those off. A passphrase the app found
by itself is only ever sent to this PC, and it's never logged or shown.

Without telemetry the MFD still works on keybinds and Game.log, but the speed, fuel, gear and the like stay empty. The
environment variable that turned it on before 5.0 (`GRPC_CLIENT_SERVER_ENABLED`) isn't needed any more.

What 5.0 adds, all in the editor's Widgets tab:

| Widget | What it shows |
|---|---|
| Shields and hull | each shield face around the ship, draining towards its middle, and the hull |
| Master mode | NAV, SCM or stealth (blinking while the ship changes over), and your seat's mode: mining, scanning... |
| Quantum jump | spooling and calibration, then the destination, the distance and the time left |
| Where you are | the place, and its planet or system |
| Contract | the one you're tracking: what to do next, how far along it is, the time left |
| Food and water | with your heart rate, body temperature, and radiation if there's any |

Warnings also shows a badly damaged hull (under 50%, red under 25%) and any shield face that's down. Location shows
your CrimeStat. The **Master mode** button preset is lit in NAV. Gauges and lit buttons take an accent color from
whoever made the ship you're in (aqua for Origin, blue for RSI...); **Settings > Panels** turns that off.

New panels are white, with grey for names and for what's off, so color is left for what needs you. Panels you've saved
keep the colors they have: to change one, pick **Clear white** under **Colors**. **Hornet green** is there too.

`SC-MFD.exe --telemetry-schema "<path to StarCitizen.exe>"` prints the telemetry schema that build carries. The 5.0
one is in [telemetry-schema-live.proto](telemetry-schema-live.proto), and it's built into the app for when the game's
own file can't be read.

## Command line

```
SC-MFD.exe                     the MFD app (fullscreen on the MFD's screen, with a tray icon)
SC-MFD.exe --window            a window preview on your main monitor, for trying it without the MFD
SC-MFD.exe --map               start with the button-mapping wizard
SC-MFD.exe --background        start in the tray, screen off until it's needed (used by "start with Windows")
SC-MFD.exe --replace           close the running MFD app first (a restart)
SC-MFD.exe --list              list monitors, game controllers, and which MFD and screen each MFD would use
SC-MFD.exe --snapshot DIR      render every page to a PNG in DIR, then exit
SC-MFD.exe -v                  a more detailed log (every button press, what frames cost)
SC-MFD.exe --mfds N            run N MFDs (also: "mfds": {"count": N} in my-setup/config.json)
SC-MFD.exe --window --mfds 3   three window previews side by side, to try several MFDs without the hardware

SC-MFD.exe --editor            open the editor in your browser
           --mfd N             edit MFD N's panels (my-setup/mfdN)
           --folder DIR        where your panels are (default: my-setup)
           --port N            listen on this port (default: any free one)
           --no-browser        print the address instead of opening it
           --start-from DIR    make your first panel from an older config.json in DIR
```

## Where things are kept

Everything is in a `my-setup` folder next to `SC-MFD.exe` (set `SCMFD_DATA` to keep it somewhere else):

| File | What it is |
|---|---|
| `config.json` | settings: screens, power, brightness, the MCDU and the UFC |
| `panels/` | your panels |
| `state.json` | what the app remembers between runs (the page, levels set by hand) |
| `scmfd.log` | the app's log (`scmfd-window.log` with `--window`); `editor.log` the editor's |
| `mfd2/`, `mfd3/`... | MFD 2 and up: the same files, for that MFD |

A `my-setup` folder from an older version carries over. The editor's Panels tab saves a backup of your whole setup in one file, and restores one.

## When something doesn't work

- **Start with the log**: `my-setup/scmfd.log`. Run `SC-MFD.exe -v` for more detail.
- **An MFD stays dark**: press one of its buttons (they power down a minute after the game closes). Check
  `SC-MFD.exe --list` sees its screen and its controller.
- **One MFD's lights don't follow the others**: SimAppPro is probably setting them too (see
  [Brightness and lights](#brightness-and-lights)).
- **Keybinds don't reach the game**: they're only sent while Star Citizen is the window in front.
- **The UFC or MCDU isn't found**: unplug it and plug it back in; the app notices within seconds. Close SimAppPro if
  it's driving the same panel. For a MOZA CDU, close MOZA Cockpit.
- **"An MFD app is already running"**: use Exit in the tray menu, or run `SC-MFD.exe --replace`.
