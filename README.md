# SC MFD (Rust)

A Rust port of [SC MFD](https://github.com/poxin13/sc-mfd) by poxin13. It turns the WINCTRL CarrierAce MFD into a
Star Citizen panel. The MFD's buttons send your keybinds to the game, and its screen shows ship status, cautions, the
executive hangar timer and more. It also has a panel editor that runs in your browser, with a live preview.

The original is Python with pygame, packaged with PyInstaller. This port is a single native `SC-MFD.exe` of about 5 MB
with no runtime to install. The editor's web page, the presets, the example panel and the ship list are all built into
the exe.

## What it drives

| Panel | What it does |
|---|---|
| CarrierAce MFD (up to eight; the left, centre and right parts) | Star Citizen pages on its screen; its 20 buttons send your keybinds; its knobs set brightness, as on the F/A-18 |
| WINCTRL 32 MCDU | ship, flight, nav, systems and game pages on its text screen, Airbus style; its keys can send keybinds |
| CarrierAce UFC (2) + HUD panel | speed, altitude, gear, power and more on its segment glass, or anything you write from the game's signals; its buttons can send keybinds |
| WINCTRL 32 ECAM | Star Citizen's caution lights on its key lamps (or any state you choose); its keys can send keybinds |
| WINCTRL 32 FCU + EFIS | speed, heading, altitude, vertical speed and two numbers of your choice on their glass, states on their lamps; new, off until switched on |

## Getting it

Download the zip from [Releases](https://github.com/Septimus4/sc-mfd-rs/releases), unzip it into a folder of its own and run `SC-MFD.exe`. Your
settings and panels go in a `my-setup` folder next to it. The tray menu tells you when there's a newer version.

## Opening the editor (the configuration page)

The editor is a web page served by the app on your own PC, at `http://127.0.0.1:<port>`. Open it any of these ways:

- **The tray icon**: right-click it, then **Open the editor (panels and settings)**.
- **On an MFD**: press MENU, then **EDITOR**.
- **From a command line**: `SC-MFD.exe --editor`.

It opens in your default browser. The address carries a key that changes every time the editor starts, so a bookmark
won't work later: open it again from the tray instead. `SC-MFD.exe --editor --no-browser` prints the address instead
of opening it. Only your own PC can reach it.

The [user guide](docs/user-guide.md) explains each tab.

## Documentation

- [User guide](docs/user-guide.md): installing, the editor, several MFDs, the MCDU, the UFC, telemetry, the command
  line, troubleshooting.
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

This started as a port of poxin13's SC MFD, which is under the MIT License (© 2026 poxin13). That license allows
relicensing a derived work, and its notice is kept in `THIRD-PARTY-NOTICES.md`, along with the licenses of the Rust
crates the exe is built from.
