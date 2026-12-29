# Development

Building, testing and releasing SC MFD. How the code fits together is in [architecture.md](architecture.md).

## Building

You need Windows and Rust (stable, MSVC toolchain).

```powershell
cargo build --release
```

The exe is `target\release\SC-MFD.exe`. Close a running copy first (`SC-MFD.exe --replace` does it for you when you
start the new one), or the build can't replace the file.

The update check is off unless you build with a repository to check against. The release workflow sets this to the
GitHub repository it runs in:

```powershell
$env:SCMFD_RELEASE_REPO = "owner/name"
cargo build --release
```

Without it the app never looks for updates, and the tray menu only shows the version.

## Trying it without touching your setup

Set `SCMFD_DATA` to a scratch folder and the app keeps its `my-setup` there instead of next to the exe:

```powershell
$env:SCMFD_DATA = "$env:TEMP\scmfd-try"
.\target\release\SC-MFD.exe --window --mfds 3
```

`--window` draws each MFD in a window on your main monitor, so you don't need the hardware for most work.
`--snapshot DIR` renders every page to a PNG and exits. `-v` logs every button press and, every 10 seconds, what
each MFD's frames cost:

```
MFD 1: 219 updates, 219 drawn, 193 glows, 10 whole, 197 sent in 10 s; 7.0% of a core (1.3% updating, 1.9% sending)
```

"Whole" counts the pages that were drawn from nothing. If it's close to "drawn", something on the page is stopping the app
from redrawing only what changed.

## Tests

```powershell
cargo test
```

That runs everything that doesn't need the hardware: the pages all draw, the glow cache gives the same picture as a
fresh glow, the binding language, the signals, the settings commands, the editor's file whitelist and key check,
version numbers, the UFC glass and segment map, the MCDU screen, a made-up MOZA CDU, the device safety
checks, and more.

Some tests are left out (`#[ignore]`) because they need the real panels or print things to look at:

| Test | Needs | What it does |
|---|---|---|
| `frame_time` | nothing | how long each page takes to draw: from nothing, unchanged, and as in flight |
| `screens` | nothing | draws the ready-made panels in made-up Origin and RSI ships, as PNGs in the folder that `SCMFD_SCREENS` names |
| `view_screens` | nothing | draws every page of FLY, SHIP and FIGHT, reached the way a flight does, in the same folder |
| `square_screens` | nothing | the same on a MOZA FMP18 display (800x800, no black buttons) |
| `print_glyphs` | nothing | prints a few MCDU glyphs as text, to check the font |
| `segment_survey` | the UFC, app closed | lights the glass segments the map doesn't know, then every segment, then blanks it (only `SET_LCDS` is sent) |
| `button_capture` | the UFC, app closed | names each control, waits for you to use it, and writes what it saw to `target/ufc-buttons.json` (read only) |

Run one with:

```powershell
cargo test --release frame_time -- --ignored --nocapture
```

Before sending a change, run what the CI runs:

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

The code is formatted with `rustfmt` (lines up to 120, see `rustfmt.toml`); `cargo fmt` fixes it.

## CI/CD

Both workflows run on GitHub's Windows runners.

```mermaid
flowchart LR
    push["push or pull request"] --> ci
    subgraph ci["CI (.github/workflows/ci.yml)"]
        fmt["cargo fmt --check"] --> clippy["clippy, warnings are errors"] --> test["cargo test"] --> js["editor.js syntax check"] --> build["release build"] --> zip["package, upload the zip"]
    end
    tag["push a tag v0.2.0"] --> rel
    subgraph rel["Release (.github/workflows/release.yml)"]
        check["the tag matches Cargo.toml"] --> rtest["cargo test"] --> rbuild["release build,<br/>update check pointed at this repo"] --> rzip["package"] --> publish["GitHub release with the zip<br/>and its SHA-256"]
    end
```

Dependabot (`.github/dependabot.yml`) opens a pull request once a week when an action or a crate has a new version.
Crate updates come grouped in one, and only those that don't break the API (for a 0.x crate, only patch versions).
A breaking upgrade (a new major version, or 0.17 to 0.18) is done by hand and tested on the real panels.

### Making a release

1. Set the new version in `Cargo.toml` (`version = "0.2.0"`) and build once, so `Cargo.lock` follows.
2. Commit and push.
3. Tag it and push the tag:

   ```powershell
   git tag v0.2.0
   ```

   ```powershell
   git push origin v0.2.0
   ```

The release workflow builds it and publishes `SC-MFD-0.2.0-win64.zip`. Apps built by an earlier release see the new
version in their tray menu.

To build the same zip locally, after a release build:

```powershell
.\scripts\package.ps1
```

It writes `dist\SC-MFD-<version>-win64.zip` (the exe, `LICENSE`, `README.md`, `THIRD-PARTY-NOTICES.md` and `docs\`)
and a `.sha256` next to it.

## Rules for the code

These protect the hardware, the game and your settings. Keep to them in any change.

- **Only write what's known to be safe to a device.** Each driver sends only the reports listed in
  [hardware.md](hardware.md), and checks again right before writing. Never try unknown report ids or opcodes on a
  panel to see what they do: a wrong write can change a device's settings for good.
- **Never write to a device that isn't confirmed** as the one expected (its USB ids match, see
  [hardware.md](hardware.md)).
- **Keys always get released.** Anything pressed through `KeySender` is let go when it's dropped, even on a crash.
- **Nothing private in the log**: not the editor's key, not your aUEC balance.
- **Wait on events, not timers.** Device changes come from Windows (`WM_DEVICECHANGE`), the editor link is a long
  poll, and pages are only drawn again when something may have changed. Add a polling loop only when there's no event
  to wait for, and keep it slow.
- **Keep the main loop free.** Anything that can block (a device, a file, the network) runs on its own thread and
  hands results over.
- **Settings files are written whole** (`util::write_bytes_atomic`), never in place.

## Layout of the repository

```
src/                 the Rust code (one module per file, see architecture.md)
assets/              built into the exe: the editor's page, presets, the example panel, the ship list, game packs,
                     the MCDU font, the UFC segment map, the icon
docs/                this documentation
scripts/package.ps1  builds the release zip
.github/             CI, release and Dependabot
```
