# SC MFD

SC MFD turns the WINCTRL CarrierAce MFD into a Star Citizen panel. The MFD's buttons send your keybinds to the game,
and its screen shows what your ship is doing, from Star Citizen 5.0's own telemetry. It drives other WINCTRL panels
too, and you set it all up in an editor that runs in your browser.

**Testers wanted:** 0.3.0 adds MOZA's FMP18, MA3F and MB7F, but nobody has tried it on the real panels yet. If you have
one, [please help](#moza-testers-wanted).

![The FLY, SHIP and FIGHT panels side by side: speed and heading, systems, guns and shields](docs/images/panels.png)

*FLY, SHIP and FIGHT. The pictures of the panels on this page are drawn by the app itself, with a made-up ship. They
aren't photos of an MFD in the game.*

It's a single `SC-MFD.exe` of under 7 MB, written in Rust, with nothing to install.

## Panels that follow the flight

Three ready-made panels, one per job. Each picks its page by what the ship is doing:

| Panel | For | Its pages |
|---|---|---|
| FLY | flying | height and gear near the ground, speed and heading in flight, a jump step by step |
| SHIP | the ship | what to switch on next in a cold start, then systems, shields and hull |
| FIGHT | a fight | guns, shields side by side, decoys and noise |

![FLY taking off, in a quantum jump, and landing too fast](docs/images/fly.png)

*FLY at take-off, in a quantum jump, and sinking too fast on landing.*

The line at the bottom says what happened and why. White is news, amber needs your attention and red needs you now. If
a button answers the problem, the line names it.

![SHIP in a cold start and with damage, and FIGHT with a missile coming](docs/images/alerts.png)

*SHIP in a cold start, SHIP with damage, and FIGHT with a missile coming.*

You can also arrange a panel yourself from widgets, or start from MIXED, which has a bit of everything. The
[user guide](docs/user-guide.md#fly-ship-and-fight) has the details.

## What it drives

| Panel | What it does |
|---|---|
| CarrierAce MFD (up to eight; the left, centre and right parts) | Star Citizen pages on its screen; its 20 buttons send your keybinds; its knobs set brightness, as on the F/A-18 |
| WINCTRL 32 MCDU | ship, flight, nav, systems and game pages on its text screen, Airbus style; its keys can send keybinds |
| CarrierAce UFC (2) + HUD panel | speed, altitude, gear, power and more on its segment glass, or anything you write from the game's signals; its buttons can send keybinds |
| WINCTRL 32 ECAM | Star Citizen's caution lights on its key lamps (or any state you choose); its keys can send keybinds |
| WINCTRL 32 FCU + EFIS | speed, heading, altitude, vertical speed and two numbers of your choice on their glass, states on their lamps; new, off until switched on |
| MOZA FMP18 (the two DDIs and the AMPCD) | the same Star Citizen pages, buttons and knobs as the CarrierAce MFD. No button lights yet. **Not tried on a real one** |
| MOZA MA3F (Airbus MCDU) and MB7F (Boeing CDU) | the same pages, keys and lamps as the WINCTRL MCDU. **Not tried on a real one** |

### MOZA testers wanted

The MOZA support was written from other people's notes, without the hardware, so expect things to be wrong. If you have
an FMP18, an MA3F or an MB7F, please try it and
[open an issue](https://github.com/Septimus4/sc-mfd-rs/issues/new?title=MOZA%20test), also if everything works. Say:

- which panel you have;
- **FMP18:** whether each display is found, left and right are the right way round, the labels line up with the buttons,
  and every button and knob does what its label says;
- **MA3F / MB7F:** whether the pages come up, the keys and lamps work, and the panel's own pages and brightness are back
  after you close the app (close MOZA Cockpit first: only one program can use the panel).

Run `SC-MFD.exe -v` and add `my-setup/scmfd.log`. Read it through before you post it, as issues are public. How each
panel should behave is in the [user guide](docs/user-guide.md#moza-panels).

## Getting it

Download the zip from the [latest release](https://github.com/Septimus4/sc-mfd-rs/releases/latest), unzip it into a
folder of its own and run `SC-MFD.exe`. It knows the MFD's buttons already (MAP in MENU teaches them again). Your settings
and panels go in a `my-setup` folder next to it. The tray menu tells you when there's a newer version.

The exe isn't signed, so Windows may warn you the first time you run it. You can also [build it yourself](#building).

### Switching on the telemetry

Star Citizen 5.0 keeps its telemetry off until you switch it on:

1. In the game, open **Options > Comms, FOIP, VR & Head Tracking**.
2. Set **Game Telemetry** to **Yes**, and leave **Local Services Access** on **Local Only**.
3. Apply. The app finds the passphrase the game makes by itself.

Without telemetry the buttons still work, but speed, fuel, gear and the like stay empty. The app only listens to
the telemetry, and it never reads the game's memory.

## The editor

![The editor: the MFD with its buttons on the left, the selected button's settings on the right](docs/images/editor.png)

Choose what each button does, arrange the middle, and see it all as the MFD will draw it. The list beside the preview
shows your panel in other situations, such as landed, hit or on foot.

The editor is a web page served by the app on your own PC, at `http://127.0.0.1:<port>`. Open it any of these ways:

- **The tray icon**: right-click it, then **Open the editor (panels and settings)**.
- **On an MFD**: press MENU, then **EDITOR**.
- **From a command line**: `SC-MFD.exe --editor`.

It opens in your default browser. The address carries a key that changes every time the editor starts, so a bookmark
won't work later: open it again from the tray instead. `SC-MFD.exe --editor --no-browser` prints the address instead
of opening it. Only your own PC can reach it.

The [user guide](docs/user-guide.md) explains each tab.

## Performance

Star Citizen is heavy enough on its own, so the app draws only what changed, and draws less when nothing is happening.

| Whole app, telemetry coming in 20 times a second | Processor, share of one core | Memory |
|---|---|---|
| One MFD, FLY in cruise | 5.2% | 27 MB |
| One MFD, SHIP in cruise | 3.5% | 27 MB |
| One MFD, FIGHT with damage | 3.8% | 27 MB |
| One MFD, game in its main menu | 3.0% | 26 MB |
| Three MFDs: FLY, SHIP and FIGHT in cruise | 9.7% | 65 MB |

That's a share of **one** core. The test PC runs 24 threads, so three MFDs take about 0.4% of its whole processor.

| Drawing one page | FLY | SHIP | FIGHT |
|---|---|---|---|
| in flight, only what changed | 0.9 ms | 1.1 ms | 0.7 ms |
| the whole page and its glow | 3.7 ms | 3.7 ms | 3.0 ms |

How it stays light:

- The pages are drawn on the processor, which leaves the graphics card to the game.
- The glow is worked out again only around what changed, and icons and dials are kept ready to copy.
- A picture that's the same as the one on screen isn't sent again.
- With no telemetry, input or alert, an MFD draws 5 times a second instead of up to 30. With its screen off, it draws nothing.

<details>
<summary>How it was measured</summary>

- On an Intel Core Ultra 9 275HX with Windows 11, with a release build, in December 2026.
- A stand-in for the game sent made-up telemetry, and the MFDs were preview windows (`--window`). **It hasn't been
  measured with the real game or on a real MFD**, where sending the picture over USB can cost more.
- The first table is the middle of three runs of 6 seconds each, from the processor cycles the app used. Memory is what
  the app keeps for itself.
- The second table is the middle of many frames, from a benchmark you can run:

```powershell
cargo test --release frame_time -- --ignored --nocapture
```

To see what it costs on your own PC, run `SC-MFD.exe -v`: every 10 seconds, each MFD logs what its frames cost.

</details>

## Documentation

- [User guide](docs/user-guide.md): installing, the editor, several MFDs, the MCDU, the UFC, MOZA panels, telemetry,
  the command line, troubleshooting.
- [Hardware](docs/hardware.md): the panels, their USB ids, and exactly what's sent to each.
- [Architecture](docs/architecture.md) and [development](docs/development.md): how it's built, testing, CI and
  releases.
- [Design](docs/DESIGN.md): what's planned and why.

## Building

Rust (stable, MSVC) on Windows:

```powershell
cargo build --release
cargo test
```

More in [docs/development.md](docs/development.md).

## License

GNU General Public License, version 3 or later (`GPL-3.0-or-later`). See `LICENSE`.

Parts of it come from other projects. Their notices are in `THIRD-PARTY-NOTICES.md`, along with the licenses of the
Rust crates the exe is built from.
