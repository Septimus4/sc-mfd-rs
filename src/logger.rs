//! A small logger: lines go to a file in my-setup (and to the console when there is one).
use std::io::Write;
use std::sync::Mutex;

struct Logger {
    file: Mutex<Option<std::fs::File>>,
    verbose: bool,
    console: bool,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // other crates' debug lines are only noise here, and the HTTP client's would write the editor's key in the file
        let ours = !m.target().contains("::") || m.target().starts_with("SC_MFD") || m.target().starts_with("sc_mfd");
        m.level() <= if self.verbose && ours { log::Level::Debug } else { log::Level::Info }
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let (y, mo, d, h, mi, s, _) = crate::util::local_now();
        let ms = (crate::util::now().fract() * 1000.0) as u32;
        let module = r.module_path().unwrap_or("").trim_start_matches("sc_mfd::").trim_start_matches("SC_MFD::");
        let module = if module == "SC_MFD" { "main" } else { module };
        let line = format!(
            "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02},{ms:03} {:<7} scmfd.{module}: {}\n",
            r.level(),
            r.args()
        );
        if self.console {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

/// Start logging to this file. The file is kept small: past 2 MB it starts over.
pub fn init(path: &std::path::Path, verbose: bool, console: bool) {
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if std::fs::metadata(path).map(|m| m.len() > 2 << 20).unwrap_or(false) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path).ok();
    let logger = Box::new(Logger { file: Mutex::new(file), verbose, console });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(if verbose { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
}

/// Log to the console only (snapshots).
pub fn init_console(verbose: bool) {
    let logger = Box::new(Logger { file: Mutex::new(None), verbose, console: true });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(if verbose { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
}
