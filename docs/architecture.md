# Architecture

How SC MFD is put together: the processes, the threads, the main loop, where the data comes from and how it reaches
the panels. For why it's built this way, and what comes next, see [DESIGN.md](DESIGN.md).

## The big picture

One exe, two processes: the **MFD app** (`SC-MFD.exe`) runs the panels, and the **editor** (`SC-MFD.exe --editor`) is
a local web server for the configuration page. They talk over 127.0.0.1 only.

```mermaid
flowchart LR
    subgraph game["Star Citizen"]
        tlm["telemetry stream"]
        log["Game.log"]
        win["game window<br/>(keybinds)"]
    end
    subgraph app["SC-MFD.exe (the MFD app)"]
        src["sources<br/>telemetry, Game.log, hangar"]
        sig["signals"]
        mfd["MFD pages<br/>(one app per MFD)"]
        desk["desk: MCDU, UFC + HUD"]
        keys["key sender"]
    end
    subgraph editor["SC-MFD.exe --editor"]
        web["web server<br/>127.0.0.1, random key"]
        prev["live preview"]
    end
    browser["your browser"]
    hw["WinWing and MOZA panels<br/>MFDs, MCDU, UFC + HUD"]

    tlm --> src
    log --> src
    src --> sig
    sig --> desk
    src --> mfd
    mfd -- "screens (DisplayLink), lamps" --> hw
    desk -- "screen, glass, lamps" --> hw
    hw -- "buttons, knobs (HID)" --> mfd
    hw -- "keys, knobs (HID)" --> desk
    mfd --> keys
    desk --> keys
    keys -- "SendInput" --> win
    browser <--> web
    web <-- "settings, Show on MFD" --> app
    web --- prev
```

## Modules

| Module | What it does |
|---|---|
| `main` | command line, the single-instance check, the log, starting the MFD apps or the editor |
| `cockpit` | the main loop that runs every MFD (below) |
| `app`, `core`, `pages`, `widgets`, `wizard`, `effects` | one MFD: its pages, buttons, the ship page's widgets, the mapping wizard, the screen effects |
| `story`, `views`, `ink` | FLY, SHIP and FIGHT: which moment of the flight it is and what just happened (`story`, once for each MFD), the pages for it (`views`), and their icons, arcs and tiles, kept once drawn (`ink`) |
| `render`, `canvas`, `styles`, `crt`, `alerts` | the software renderer: fonts (fontdue), glow, button marks, the CRT animations, the HIT and missile alerts |
| `hid`, `hw`, `keys` | reading game controllers over HID, finding the MFD, sending keys to the game (SendInput scan codes) |
| `screen`, `lights`, `winmon`, `window` | the MFD's DisplayLink screen (finding it, DDC/CI power and backlight), its button lights, the fullscreen window |
| `power`, `tray`, `startup`, `sounds` | turning the MFDs on and off with the game, the tray icon and menu, start with Windows, button sounds |
| `telemetry`, `sctelemetry`, `proto`, `passphrase` | Star Citizen's telemetry stream (gRPC over a local port; the schema read from the game's exe, or the built-in one) |
| `gamelog`, `situation`, `ships`, `hangar` | Game.log, where you are, the ship list, the exec hangar timer |
| `signals`, `expr`, `games` | the game's data as named signals, the binding language, game packs |
| `desk`, `mcdu`, `mcdu_pages`, `ufc`, `ufc_pages` | the other panels, run by MFD 1: their drivers and what they show |
| `moza` | MOZA's MA3F and MB7F, run by `mcdu`'s thread in place of a WINCTRL MCDU: their serial protocol, as a state machine that's given bytes and the time |
| `panel`, `book`, `layout`, `config` | your panels, the 1/2/3 switch, the widget layout, the settings files |
| `editor`, `preview`, `mirror` | the editor's web server, its live preview, and the link between the editor and the app |
| `util`, `logger`, `net`, `procs`, `latest`, `release`, `checks` | helpers: files, time, the log, HTTPS, processes, background jobs, the update check, setup checks |

## Threads

The main thread runs the windows and every MFD. Everything that waits (devices, files, the network) has a thread of
its own and hands its results over through channels or a mutex, so the main loop never blocks.

| Thread | Waits on | Hands over |
|---|---|---|
| main | window messages, or the next frame due | draws and shows each MFD |
| `tray` | the tray icon's window messages (menu, power, display and device changes) | tray commands |
| `hid-N` | a device coming or going | MFD N's controller, when it's found |
| `hid-read-N` | MFD N's buttons and knob (a blocking read) | button and axis reports |
| `mcdu`, `mcdu-keys` | screen and lamp changes / the MCDU's keys | writes to the MCDU / key events |
| `ufc`, `ufc-keys` | glass and lamp changes / the UFC's buttons and knobs | writes to the UFC / key and axis events |
| `keys` | a keybind to play | SendInput, with every key released at the end (or on a crash) |
| `telemetry` | the game's telemetry stream | ship data |
| `gamelog` | Game.log growing (read every half second) | events: ship, location, deaths |
| `game watch` | every 2 s: is Star Citizen running, and in front? | power rules' input |
| `mirror`, `mirror buttons` | the editor (is it open? what does it want?) | settings commands, Show on MFD pictures |
| `hangar`, `ships`, `release`, `startup` | the network, now and then | the hangar timer, the ship list, a newer version |

In the editor process: `web` accepts connections and hands each request to a `web request` thread (at most 32 at
once); one session thread owns the panels being edited and the preview.

## The main loop

`cockpit::run` keeps every MFD at its own frame rate in one loop:

```mermaid
flowchart TD
    wait["sleep until the first MFD is due,<br/>or a window message arrives"] --> pump["hand each window message<br/>to the MFD it's for"]
    pump --> each{"for each MFD:<br/>due, or just clicked?"}
    each -- yes --> update["update: read its buttons, power,<br/>lights, the desk (MFD 1)"]
    update --> seen{"is its screen there?"}
    seen -- no --> levels
    seen -- yes --> busy{"busy? input in the last 2 s,<br/>telemetry live, an animation or alert"}
    busy -- "no, and drawn < 0.2 s ago" --> levels
    busy -- yes --> draw["draw the page<br/>(only what changed gets its glow again)"]
    draw --> same{"same picture as<br/>the one on screen?"}
    same -- "yes (and shown < 1 s ago)" --> levels
    same -- no --> present["send it to the screen"]
    present --> levels["hand out knob levels<br/>(a UFC knob can set every MFD)"]
    levels --> wait
    each -- no --> levels
```

Buttons are read at the full frame rate (30 a second by default) even when nothing is drawn, so a press is answered
straight away. Drawing is most of the cost: a whole page with its glow takes about 4 ms. So an MFD whose screen is off
draws nothing, an idle one draws 5 times a second, and the glow (a blur over the whole page) keeps every step of its
work (`glow`): when a number changes, only the part of each row that the change reaches is worked out, dimmed and
copied again, which takes about 0.3 ms. Tests check that this gives exactly the picture that drawing it all would. Each
telemetry frame is read once, however often the MFDs draw. On a desk with three MFDs, that took the idle app from about 40% of one CPU core to
about 5% (2% with the screens off). With `-v`, each MFD logs what its frames cost every 10 seconds.

## From the game to the UFC glass

The UFC shows bindings over **signals**: the game's data as named values. This is phase 1 of the modular design
([DESIGN.md](DESIGN.md), section 11).

```mermaid
flowchart LR
    t["ShipData<br/>(telemetry, Game.log)"] --> s["signals::star_citizen<br/>ship.speed = 212<br/>ship.gear = DEPLOYED<br/>power.SHLD = on"]
    p["game pack<br/>assets/games/star-citizen.json<br/>titles + ready-made choices"] --> b
    c["config.json ufc<br/>a choice's id, or your own"] --> b["ufc_pages::Binding<br/>expr: round(ship.speed)"]
    s --> b
    b --> g["Glass<br/>SP 213, :GEAR, 3"]
    g --> d["ufc driver<br/>SET_LCDS, only on change"]
```

A signal the game isn't sending is *missing*, not zero, and so is anything worked out from it (`expr.rs`), so a
window shows `-` rather than a wrong number. The pack names the signals in plain words for the editor, and holds the
ready-made choices, so supporting another game would be a new pack rather than new code.

## The editor and the app

The editor runs as its own process, so a problem in the page can't take the panels down. The MFD app finds it
through `my-setup/editor.json` (its port and key) and keeps one request open to it (a long poll): the editor answers
when there's a new picture to show or a command from the page, so nothing waits on a timer:

```mermaid
sequenceDiagram
    participant B as Browser
    participant E as Editor (127.0.0.1)
    participant A as MFD app
    B->>E: POST /api/app {"command": "ufc:option3=gear"} (with the key)
    E->>E: check: the host, the origin, the key, the command is allowed
    A->>E: GET /api/mfd/picture (held open until there's news)
    E-->>A: X-Commands: ["ufc:option3=gear"]
    A->>A: desk.command: check it, save config.json, apply it
    A->>E: POST /api/mfd/settings (the app's state, including the desk's)
    B->>E: GET /api/app (every second)
    E-->>B: the app's state: the tab shows the change
```

The editor only listens on 127.0.0.1; every API request needs the random key the editor made when it started, and
requests from other websites (by their `Origin` and `Sec-Fetch-Site`) or other host names (DNS rebinding) are refused.
Commands to the app go through an allow-list (`mirror::COMMANDS`), and the app checks each value again before using
it.

## Safety rules in the code

- **Devices**: only the reports listed in [hardware.md](hardware.md) are ever written; each driver checks just before
  writing, and refuses anything else.
- **Keys**: a key pressed is always released, even if the app crashes (`KeySender`'s `Drop`), and keys only go to the
  game while it's the window in front.
- **Files**: settings are written to a temporary file, flushed to disk, then renamed over the old one, so they're
  never half written.
- **Crashes** are written to the log with the thread and the place; a background job that panics is caught and
  logged, and the rest keeps running.
- **Nothing private in the log**: the HTTP library's own debug lines (which carry the editor's key) are left out.
