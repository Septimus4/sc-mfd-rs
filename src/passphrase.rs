//! The game's telemetry passphrase. Since 5.0 every telemetry call must carry it. The game makes one and keeps it in
//! your profile (USER\Client\<n>\Profiles\default\attributes.xml), or takes it from user.cfg, so there's nothing to
//! copy by hand. It's read again before each connection, so a new one ("Regenerate" in the game) is picked up.
//!
//! It's a secret: it's never logged, saved, shown or sent to the editor, and one found in the game's files only ever
//! goes to this PC (see `for_address`).
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const ATTR: &str = "GameTelemetryPassphrase";
const CVAR: &str = "server.game.telemetry.passphrase";
/// the longest one the game takes
const MAX: usize = 128;

/// As it's sent: trimmed, printable ASCII, not too long. None if it can't be one.
fn clean(text: &str) -> Option<String> {
    let t = text.trim();
    let ok = !t.is_empty() && t.len() <= MAX && t.bytes().all(|b| (0x20..0x7f).contains(&b));
    ok.then(|| t.to_string())
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#34;", "\"")
        .replace("&amp;", "&")
}

/// An attribute's value in one XML tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)? + key.len();
    let len = tag[start..].find('"')?;
    Some(&tag[start..start + len])
}

/// The passphrase in an attributes.xml.
fn in_profile(xml: &str) -> Option<String> {
    let tag = xml.split('<').find(|t| t.starts_with("Attr ") && attribute(t, "name") == Some(ATTR))?;
    clean(&unescape(attribute(tag, "value")?))
}

/// The passphrase in a user.cfg: the last line that sets it counts.
fn in_cfg(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case(CVAR))
        .filter_map(|(_, v)| clean(v.trim().trim_matches('"')))
        .next_back()
}

fn read(path: &Path) -> Option<String> {
    Some(String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned())
}

/// The passphrase one install of the game uses (its folder holds Bin64), and when that was last written.
fn in_install(root: &Path) -> Option<(SystemTime, String)> {
    let age = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let cfg = root.join("user.cfg");
    if let Some(p) = read(&cfg).as_deref().and_then(in_cfg) {
        return Some((age(&cfg), p));
    }
    std::fs::read_dir(root.join("USER").join("Client"))
        .ok()?
        .flatten()
        .map(|e| e.path().join("Profiles").join("default").join("attributes.xml"))
        .filter_map(|f| Some((age(&f), read(&f).as_deref().and_then(in_profile)?)))
        .max_by_key(|(t, _)| *t)
}

/// The passphrases of these installs, newest first, each one once.
fn in_installs(roots: &[PathBuf]) -> Vec<String> {
    let mut found: Vec<_> = roots.iter().filter_map(|r| in_install(r)).collect();
    found.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let mut out: Vec<String> = vec![];
    for (_, p) in found {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The passphrases to connect with, likeliest first. chosen: the one in config.json, which is then the only one.
/// exe: the running game's exe, if it's known: LIVE and PTU each have their own, so only that install's will do.
/// Otherwise it could be any install's.
pub fn find(chosen: &str, exe: Option<&str>) -> Vec<String> {
    if let Some(p) = clean(chosen) {
        return vec![p];
    }
    match exe.and_then(|e| Path::new(e).parent()?.parent()) {
        Some(root) => in_installs(&[root.to_path_buf()]),
        None => in_installs(&crate::gamelog::installs()),
    }
}

/// `find`, for this address: the connection isn't encrypted, so the game's own passphrases never leave this PC. One
/// you typed into config.json goes where config.json says.
pub fn for_address(address: &str, chosen: &str, exe: Option<&str>) -> Vec<String> {
    let local = address.to_socket_addrs().map(|mut a| a.all(|a| a.ip().is_loopback())).unwrap_or(false);
    if local || clean(chosen).is_some() {
        find(chosen, exe)
    } else {
        vec![]
    }
}

/// Which passphrases the game has refused, so that the next call tries another.
#[derive(Default)]
pub struct Tries {
    refused: Vec<String>,
}

impl Tries {
    /// The one to try now: the first that hasn't been refused.
    pub fn pick(&self, all: &[String]) -> Option<String> {
        all.iter().find(|p| !self.refused.contains(p)).or(all.first()).cloned()
    }

    /// The game refused this one. True if that was the last of them; then they're all tried again, from the first.
    pub fn refuse(&mut self, pass: &str, all: &[String]) -> bool {
        self.refused.push(pass.to_string());
        let done = all.iter().all(|p| self.refused.contains(p));
        if done {
            self.refused.clear();
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_from_the_games_files() {
        let xml = r#"<Attributes Version="1">
            <Attr name="GameTelemetryPassphraseHint" value="no"/>
            <Attr name="GameTelemetryPassphrase" value="a&amp;b &lt;3"/>
        </Attributes>"#;
        assert_eq!(in_profile(xml).as_deref(), Some("a&b <3"));
        assert_eq!(in_profile(r#"<Attr name="GameTelemetryPassphrase" value=""/>"#), None);
        assert_eq!(in_profile("<Attr name=\"Other\" value=\"x\"/>"), None);
        let cfg = "r_VSync = 0\nServer.Game.Telemetry.Passphrase = \"one\"\nserver.game.telemetry.passphrase=two\n";
        assert_eq!(in_cfg(cfg).as_deref(), Some("two"));
        assert_eq!(in_cfg("server.game.telemetry.enabled = 1"), None);
        assert_eq!(clean(&"x".repeat(129)), None, "longer than the game takes");
        assert_eq!(clean("p\u{e9}"), None, "only plain letters go in a header");
    }

    #[test]
    fn found_in_the_running_games_folder() {
        let root = std::env::temp_dir().join(format!("scmfd-pass-{}", std::process::id()));
        let profile = root.join(r"USER\Client\0\Profiles\default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("attributes.xml"), r#"<Attr name="GameTelemetryPassphrase" value="mine"/>"#)
            .unwrap();
        let exe = root.join(r"Bin64\StarCitizen.exe").to_string_lossy().into_owned();
        assert_eq!(find("", Some(&exe)), ["mine"]);
        assert_eq!(find("typed", Some(&exe)), ["typed"], "config.json's own wins");
        assert_eq!(for_address("127.0.0.1:2942", "", Some(&exe)), ["mine"]);
        assert!(for_address("192.0.2.1:2942", "", Some(&exe)).is_empty(), "never sent to another computer by itself");
        std::fs::write(root.join("user.cfg"), "server.game.telemetry.passphrase = cfg").unwrap();
        assert_eq!(find("", Some(&exe)), ["cfg"], "user.cfg sets it for the game");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_install_has_its_turn() {
        let base = std::env::temp_dir().join(format!("scmfd-installs-{}", std::process::id()));
        let day = std::time::Duration::from_secs(86400);
        let roots: Vec<PathBuf> = [("LIVE", "live", 3), ("PTU", "ptu", 1), ("EPTU", "ptu", 2), ("HOTFIX", "", 0)]
            .iter()
            .map(|(channel, pass, age)| {
                let root = base.join(channel);
                std::fs::create_dir_all(&root).unwrap();
                let file = std::fs::File::create(root.join("user.cfg")).unwrap();
                std::io::Write::write_all(&mut &file, format!("{CVAR} = {pass}").as_bytes()).unwrap();
                file.set_modified(SystemTime::now() - day * *age).unwrap();
                root
            })
            .collect();
        let all = in_installs(&roots);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(all, ["ptu", "live"], "newest first, each once, and none for an install without one");
        let mut tries = Tries::default();
        assert_eq!(tries.pick(&all).as_deref(), Some("ptu"));
        assert!(!tries.refuse("ptu", &all));
        assert_eq!(tries.pick(&all).as_deref(), Some("live"));
        assert!(tries.refuse("live", &all), "there's no other to try");
        assert_eq!(tries.pick(&all).as_deref(), Some("ptu"), "and round again");
        assert_eq!(tries.pick(&[]), None);
    }
}
