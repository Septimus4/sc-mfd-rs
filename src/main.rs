#![cfg_attr(not(test), windows_subsystem = "windows")]
// SC MFD (Rust): a Star Citizen display for the WINCTRL CarrierAce MFD and the MOZA FMP18.
// Copyright (C) 2026 the SC MFD (Rust) authors. Parts are under the MIT License: see THIRD-PARTY-NOTICES.md.
//
// This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public
// License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later
// version. It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied
// warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
// You should have received a copy of it along with this program (LICENSE); if not, see <https://www.gnu.org/licenses/>.

//! SC MFD: turns the WINCTRL CarrierAce MFD into a Star Citizen panel.
//!
//! SC-MFD.exe runs the MFD app (with any of its options), and SC-MFD.exe --editor opens the editor.

// drawing functions take a surface, a position, a size, colours and a style: grouping those into structs would only
// move the argument lists elsewhere
#![allow(clippy::too_many_arguments, clippy::type_complexity)]
#![recursion_limit = "512"]

mod alerts;
mod app;
mod book;
mod canvas;
mod checks;
mod cockpit;
mod config;
mod core;
mod crt;
mod desk;
mod ecam;
mod editor;
mod effects;
mod expr;
mod fcu;
mod gamelog;
mod games;
mod glow;
mod hangar;
mod hid;
mod hw;
mod ink;
mod keys;
mod latest;
mod layout;
mod lights;
mod logger;
mod mcdu;
mod mcdu_pages;
mod mirror;
mod moza;
mod net;
mod pages;
mod panel;
mod passphrase;
mod power;
mod preview;
mod procs;
mod proto;
mod release;
mod render;
mod screen;
mod sctelemetry;
mod ships;
mod signals;
mod situation;
mod sounds;
mod startup;
mod story;
mod styles;
mod telemetry;
mod tray;
mod ufc;
mod ufc_pages;
mod util;
mod views;
mod widgets;
mod window;
mod winmon;
mod wizard;

use crate::core::Args;
use crate::util::Json;

/// exit code if an MFD app is already running
const ALREADY_RUNNING: i32 = 3;

const HELP: &str = "usage: SC-MFD [options]

Star Citizen display for the WINCTRL CarrierAce MFD and the MOZA FMP18

options:
  --window       run in a normal window on the main monitor (testing)
  --map          start with the button-mapping wizard
  --list         list monitors and game controllers, then exit
  --snapshot DIR render each page to a PNG in DIR, then exit
  --background   start in the tray, with the screen off until it's needed (used to start with Windows)
  -v, --verbose  log every button press
  --replace      close the MFD app that's running first (a restart)
  --mfds N       run N MFDs (default: \"mfds\": {\"count\": N} in config.json, or 1). With --window, N preview windows

  --editor       open the panel editor instead, with these options:
    --mfd N            edit MFD N's panels (my-setup/mfdN; MFD 1 is my-setup itself)
    --folder DIR       where your panels are (default: my-setup)
    --port N           the port it listens on (default: any free one)
    --no-browser       don't open it in the browser
    --start-from FILE  a config.json to make your first panel from";

/// the most MFDs one app runs
const MAX_MFDS: usize = 8;

fn pid_path() -> std::path::PathBuf {
    util::data().join("scmfd.pid")
}

/// MFD n's own folder (0-based): my-setup itself for the first, my-setup/mfd2 for the second, and so on.
fn station_folder(n: usize) -> std::path::PathBuf {
    if n == 0 {
        util::data().to_path_buf()
    } else {
        util::data().join(format!("mfd{}", n + 1))
    }
}

/// Give each MFD that hasn't been told which one it is (no device.path, role or index) a role of its own:
/// the ones plugged in now first, left to right, then the ones that aren't. The role is written into that MFD's
/// config.json, so the pairing stays the same next time even if an MFD is unplugged.
fn give_roles(setups: &mut [(usize, panel::Store, Json)]) {
    let chosen =
        |d: &Json| ["path", "role", "index"].iter().any(|k| !d[*k].is_null() && d[*k] != serde_json::json!(""));
    let family = |d: &Json| hw::is_mfd(d, hw::WINCTRL, hw::MFD_FAMILY[0].0);
    let make = |d: &Json| d["make"].as_str().and_then(hw::parse_make);
    let taken: Vec<(Option<u16>, &'static str)> = setups
        .iter()
        .filter_map(|(_, _, c)| Some((make(&c["device"]), c["device"]["role"].as_str().and_then(hw::parse_role)?)))
        .collect();
    let Some(device) = setups.iter().map(|(_, _, c)| c["device"].clone()).find(|d| family(d)) else { return };
    let present: Vec<(u16, &'static str)> =
        hw::mfd_controllers(&device).iter().filter_map(|(c, r)| Some((c.vid, (*r)?))).collect();
    let mut pool = hw::free_roles(&present, &taken).into_iter();
    for (n, store, cfg) in setups.iter_mut() {
        if !family(&cfg["device"]) || chosen(&cfg["device"]) {
            continue;
        }
        let Some((make, role)) = pool.next() else { break };
        // the make too, if there's an MFD of another make with that role
        let make = make.map(hw::make_name);
        cfg["device"]["role"] = Json::String(role.into());
        if let Some(make) = make {
            cfg["device"]["make"] = Json::String(make.into());
        }
        // only that is added to the file, which is otherwise left as it is
        let path = store.folder.join("config.json");
        let mut user = util::read_json(&path).filter(|v| v.is_object()).unwrap_or_else(util::obj);
        if !user["device"].is_object() {
            user["device"] = util::obj();
        }
        user["device"]["role"] = Json::String(role.into());
        if let Some(make) = make {
            user["device"]["make"] = Json::String(make.into());
        }
        match util::write_json(&path, &user) {
            Ok(()) => log::info!("MFD {} is the {role} one (saved in its config.json)", *n + 1),
            Err(e) => log::warn!("MFD {} is the {role} one, but that couldn't be saved: {e}", *n + 1),
        }
    }
}

/// Before an MFD's panels are first set up, say in its config.json what it's for, which picks the panels it starts
/// with: one MFD has a bit of everything; with several, the left one is for flying, the centre one for power and
/// shields, the right one for combat. An MFD that's already set up, or has a focus, is left as it is.
fn give_focus(store: &panel::Store, n: usize, count: usize) {
    if store.switch_path.exists() {
        return;
    }
    let path = store.folder.join("config.json");
    let mut user = util::read_json(&path).filter(|v| v.is_object()).unwrap_or_else(util::obj);
    if user["focus"].is_string() {
        return;
    }
    let focus = panel::focus_for(n, count);
    user["focus"] = Json::String(focus.into());
    match util::write_json(&path, &user) {
        Ok(()) => log::info!("MFD {} starts with the {focus} panels (saved in its config.json)", n + 1),
        Err(e) => log::warn!("MFD {} starts with the {focus} panels, but that couldn't be saved: {e}", n + 1),
    }
}

/// How many MFDs to run: --mfds, else "mfds": {"count": N} in my-setup/config.json, else 1.
fn mfd_count(args: &Args) -> usize {
    if let Some(n) = args.mfds {
        return n;
    }
    let cfg = util::read_json(&config::config_path()).unwrap_or(serde_json::Value::Null);
    cfg["mfds"]["count"].as_u64().map(|n| (n as usize).clamp(1, MAX_MFDS)).unwrap_or(1)
}

/// Write to the console this was started from, if there is one: the exe has no console of its own.
fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--window" => a.window = true,
            "--map" => a.map = true,
            "--list" => a.list = true,
            "--snapshot" => a.snapshot = Some(value("--snapshot")?),
            "--background" => a.background = true,
            "-v" | "--verbose" => a.verbose = true,
            "--replace" => a.replace = true,
            "--editor" => a.editor = true,
            "--folder" => a.folder = Some(value("--folder")?),
            "--port" => a.port = Some(value("--port")?.parse().map_err(|_| "--port needs a number".to_string())?),
            "--no-browser" => a.no_browser = true,
            "--start-from" => a.start_from = Some(value("--start-from")?),
            "--mfds" => {
                let n: usize = value("--mfds")?.parse().map_err(|_| "--mfds needs a number".to_string())?;
                if !(1..=MAX_MFDS).contains(&n) {
                    return Err(format!("--mfds must be 1 to {MAX_MFDS}"));
                }
                a.mfds = Some(n);
            }
            "--mfd" => {
                let n: usize = value("--mfd")?.parse().map_err(|_| "--mfd needs a number".to_string())?;
                if !(1..=MAX_MFDS).contains(&n) {
                    return Err(format!("--mfd must be 1 to {MAX_MFDS}"));
                }
                a.mfd = Some(n);
            }
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unrecognized argument: {other}")),
        }
    }
    Ok(a)
}

fn list_devices() {
    println!("Monitors:");
    for m in winmon::list_monitors() {
        println!("   {m}");
    }
    println!("Game controllers:");
    let list = hid::controllers();
    for c in &list {
        println!("   {:?}  {:04X}:{:04X}", c.name, c.vid, c.pid);
    }
    if list.is_empty() {
        println!("   (none)");
    }
    // what each MFD would use, so device.index / device.path and display.monitor can be set by hand
    let device = serde_json::json!({"vid": "4098", "pid": "BEE0"});
    println!("MFD controllers (device.index, device.role, device.path):");
    let mfds = hw::mfd_controllers(&device);
    for (i, (c, role)) in mfds.iter().enumerate() {
        println!("   {i}  {}  {}", role.map(|r| format!("MFD {r}")).unwrap_or_else(|| "     ".into()), c.path);
    }
    if mfds.is_empty() {
        println!("   (none)");
    }
    println!("MFD screens (\"auto\" gives MFD 1 the first, MFD 2 the second...):");
    let screens = winmon::mfd_screens(&winmon::list_monitors());
    for (i, m) in screens.iter().enumerate() {
        println!("   MFD {}  {m}", i + 1);
    }
    if screens.is_empty() {
        println!("   (none)");
    }
}

/// Wait for a program to end. True once it has, or if it already had.
fn ended(pid: u32, secs: f64) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true;
        }
        let done = WaitForSingleObject(h, (secs * 1000.0) as u32) == 0;
        CloseHandle(h);
        done
    }
}

/// Is this process another copy of this program? Windows may have given its number to another program since.
fn is_mfd_app(pid: u32) -> bool {
    let (Some(theirs), Ok(mine)) = (procs::exe_of_pid(pid), std::env::current_exe()) else { return false };
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let theirs = name(std::path::Path::new(&theirs));
    theirs == name(&mine) || theirs.contains("sc-mfd") || theirs.contains("scmfd")
}

/// Ask the MFD app that's running to close, as Exit in its tray menu would, and wait for it. If it doesn't, it's made
/// to. True if one was closed.
fn close_running(wait_s: f64) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(pid) = std::fs::read_to_string(pid_path()).ok().and_then(|t| t.trim().parse::<u32>().ok()) else {
        return false;
    };
    if pid == std::process::id() || !is_mfd_app(pid) {
        return false;
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let kill = |force: bool| {
        let mut cmd = std::process::Command::new("taskkill");
        cmd.args(["/pid", &pid.to_string()]);
        if force {
            cmd.arg("/f");
        }
        let _ = cmd.creation_flags(CREATE_NO_WINDOW).output();
    };
    kill(false);
    if !ended(pid, wait_s) {
        kill(true);
        ended(pid, 3.0);
    }
    true
}

fn run_app(args: Args) -> i32 {
    winmon::set_dpi_aware();
    if args.list {
        attach_console();
        list_devices();
        return 0;
    }
    let snapshot = args.snapshot.clone();
    if snapshot.is_some() {
        attach_console();
    }
    // Before touching the log: it belongs to the MFD app that's running, if there is one. This lock has the same name
    // in every version, so two of them can never react to the same button.
    if args.replace && snapshot.is_none() {
        close_running(10.0);
    }
    if snapshot.is_none() && !winmon::single_instance("SCMFD_single_instance") {
        attach_console();
        println!("An MFD app is already running. Close it first (Exit in its tray menu).");
        return ALREADY_RUNNING;
    }
    let fullscreen = !(args.window || snapshot.is_some());
    let logfile = if fullscreen {
        Some("scmfd.log")
    } else if snapshot.is_some() {
        None
    } else {
        Some("scmfd-window.log")
    };
    match logfile {
        Some(f) => logger::init(&util::data().join(f), args.verbose, true),
        None => logger::init_console(args.verbose),
    }
    log::info!("SC MFD {} starting (Rust)", env!("CARGO_PKG_VERSION"));
    // a crash says what and where in the log (there's no console to print it to)
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        log::error!("crash in thread {thread}: {info}");
    }));
    if fullscreen {
        let _ = std::fs::write(pid_path(), std::process::id().to_string());
    }
    let count = if snapshot.is_some() { 1 } else { mfd_count(&args) };
    let store = panel::Store::default_store();
    if snapshot.is_none() {
        give_focus(&store, 0, count);
    }
    let cfg = match panel::load_settings(&store, snapshot.is_none()) {
        Ok(c) => c,
        Err(e) => {
            log::error!("couldn't read the settings: {e}");
            if fullscreen {
                let _ = std::fs::remove_file(pid_path());
            }
            return 1;
        }
    };
    if count > 1 {
        log::info!("running {count} MFDs");
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(dir) = &snapshot {
            let mut app = app::App::new(args, cfg, None, None);
            app.start();
            let code = match app.snapshot(dir) {
                Ok(()) => 0,
                Err(e) => {
                    log::error!("couldn't write the snapshots: {e}");
                    1
                }
            };
            app.shutdown();
            return code;
        }
        // every MFD's settings first, so each can be given its own MFD before any of them starts
        let mut setups: Vec<(usize, panel::Store, Json)> = vec![(0, store, cfg)];
        for n in 1..count {
            let folder = station_folder(n);
            if let Err(e) = std::fs::create_dir_all(&folder) {
                log::error!("MFD {} can't have a folder of its own ({}): {e}", n + 1, folder.display());
                continue;
            }
            let store = panel::Store::new(&folder);
            give_focus(&store, n, count);
            match panel::load_settings(&store, true) {
                Ok(cfg) => setups.push((n, store, cfg)),
                Err(e) => log::error!("couldn't read MFD {}'s settings, so it's left out: {e}", n + 1),
            }
        }
        give_roles(&mut setups);
        let mut apps: Vec<app::App> = Vec::new();
        for (n, store, cfg) in setups {
            let shared = apps.first().map(|a| a.shared());
            let mut app = app::App::new_station(args.clone(), cfg, None, Some(store), n, count, shared);
            app.start();
            apps.push(app);
        }
        cockpit::run(&mut apps);
        // the first MFD last: it owns the key sender and the tray
        for app in apps.iter_mut().rev() {
            app.shutdown();
        }
        0
    }));
    if fullscreen {
        let _ = std::fs::remove_file(pid_path());
    }
    let code = result.unwrap_or_else(|_| {
        log::error!("crashed");
        1
    });
    log::info!("stopped");
    code
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(|a| a == "--telemetry-schema").unwrap_or(false) {
        attach_console();
        let code = match argv.get(1).map(|exe| sctelemetry::describe(exe)) {
            Some(Ok(text)) => {
                println!("{text}");
                0
            }
            Some(Err(e)) => {
                eprintln!("{e}");
                1
            }
            None => {
                eprintln!("usage: SC-MFD --telemetry-schema <path to StarCitizen.exe>");
                2
            }
        };
        std::process::exit(code);
    }
    let args = match parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            attach_console();
            if e.is_empty() {
                println!("{HELP}");
                std::process::exit(0);
            }
            eprintln!("{HELP}\n\nSC-MFD: error: {e}");
            std::process::exit(2);
        }
    };
    let mut args = args;
    if let (Some(n), None) = (args.mfd, &args.folder) {
        // --mfd N is short for --folder my-setup/mfdN
        let folder = station_folder(n - 1);
        let _ = std::fs::create_dir_all(&folder);
        args.folder = Some(folder.to_string_lossy().into_owned());
    }
    let code = if args.editor { editor::main(args) } else { run_app(args) };
    std::process::exit(code);
}
