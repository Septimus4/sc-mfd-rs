//! Start the MFD app when you sign in to Windows: a Task Scheduler task that runs at sign-in, or a shortcut in the
//! Startup folder if the task can't be created.
use crate::util;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TASK: &str = "SC MFD";
pub const SHORTCUT: &str = "SC MFD.lnk";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Your Startup folder.
pub fn folder() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(r"Microsoft\Windows\Start Menu\Programs\Startup")
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("SC-MFD.exe"))
}

fn run(cmd: &str, args: &[&str]) -> Option<(i32, String, String)> {
    match Command::new(cmd).args(args).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => Some((
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )),
        Err(e) => {
            log::error!("{cmd}: {e}");
            None
        }
    }
}

fn powershell(script: &str) -> bool {
    match run(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &format!("$ErrorActionPreference = 'Stop'; {script}")],
    ) {
        Some((0, _, _)) => true,
        Some((_, _, err)) => {
            log::error!(
                "{}",
                err.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect::<String>()
            );
            false
        }
        None => false,
    }
}

/// Text for a PowerShell script, exactly as it is.
fn quoted(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        if "'\u{2018}\u{2019}\u{201a}\u{201b}".contains(c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

fn task_xml() -> Option<String> {
    match run("schtasks", &["/query", "/tn", TASK, "/xml"]) {
        Some((0, out, _)) => Some(out),
        _ => None,
    }
}

/// The sign-in task: "on", "off", or None if there isn't one.
fn task() -> Option<&'static str> {
    let xml = task_xml()?;
    let settings = xml
        .split_once("<Settings>")
        .map(|(_, r)| r.split_once("</Settings>").map(|(a, _)| a).unwrap_or(r))
        .unwrap_or("");
    Some(if settings.contains("<Enabled>false</Enabled>") { "off" } else { "on" })
}

/// The folder the sign-in task starts an MFD app in.
pub fn where_() -> Option<PathBuf> {
    let xml = task_xml()?;
    let start = xml.find("<WorkingDirectory>")? + "<WorkingDirectory>".len();
    let end = xml[start..].find("</WorkingDirectory>")? + start;
    let text = xml[start..end]
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    let t = text.trim();
    if t.is_empty() {
        None
    } else {
        Some(PathBuf::from(t))
    }
}

pub fn same_folder(a: Option<&Path>, b: &Path) -> bool {
    let Some(a) = a else { return false };
    let norm = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\").trim_end_matches('\\').to_string();
    norm(a) == norm(b)
}

/// "task", "shortcut", or None if it doesn't start with Windows.
pub fn how() -> Option<&'static str> {
    if task() == Some("on") && same_folder(where_().as_deref(), util::root()) {
        return Some("task");
    }
    if folder().join(SHORTCUT).exists() {
        Some("shortcut")
    } else {
        None
    }
}

pub fn is_on() -> bool {
    how().is_some()
}

pub fn turn_on() -> bool {
    if create_task() {
        let _ = std::fs::remove_file(folder().join(SHORTCUT));
        return true;
    }
    log::warn!("couldn't create the sign-in task, so using the Startup folder instead (it starts later)");
    create_shortcut()
}

pub fn turn_off() -> bool {
    let _ = std::fs::remove_file(folder().join(SHORTCUT));
    if task().is_some() && same_folder(where_().as_deref(), util::root()) {
        if let Some((code, _, err)) = run("schtasks", &["/delete", "/tn", TASK, "/f"]) {
            if code != 0 {
                log::error!("couldn't remove the sign-in task: {}", err.trim().chars().take(300).collect::<String>());
            }
        }
    }
    !is_on()
}

fn create_task() -> bool {
    let root = util::root().to_string_lossy().into_owned();
    let script = format!(
        "$me = [Security.Principal.WindowsIdentity]::GetCurrent().Name; \
         $action = New-ScheduledTaskAction -Execute {} -Argument {} -WorkingDirectory {}; \
         $trigger = New-ScheduledTaskTrigger -AtLogOn -User $me; \
         $user = New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Limited; \
         $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 5 \
         -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew; \
         Register-ScheduledTask -TaskName {} -Description 'Star Citizen MFD display' \
         -Action $action -Trigger $trigger -Principal $user -Settings $settings -Force | Out-Null",
        quoted(&exe().to_string_lossy()),
        quoted("--background"),
        quoted(&root),
        quoted(TASK)
    );
    powershell(&script) && task() == Some("on")
}

fn create_shortcut() -> bool {
    let root = util::root().to_string_lossy().into_owned();
    let lnk = folder().join(SHORTCUT);
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath = {}; $s.Arguments = {}; \
         $s.WorkingDirectory = {}; $s.Description = 'Star Citizen MFD display'; $s.Save()",
        quoted(&lnk.to_string_lossy()),
        quoted(&exe().to_string_lossy()),
        quoted("--background"),
        quoted(&root)
    );
    powershell(&script) && lnk.exists()
}
