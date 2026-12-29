//! Is there a newer version of the app than this one? It asks GitHub for the latest release of the repository named
//! at build time (SCMFD_RELEASE_REPO, "owner/name"). Without one, it never looks. It only ever says that there's a
//! newer one: nothing is downloaded or installed.
use crate::util;
use std::sync::{Arc, Condvar, Mutex};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: Option<&str> = option_env!("SCMFD_RELEASE_REPO");
const USER_AGENT: &str = "scmfd-release/1.0";
const MAX_BYTES: usize = 256 * 1024;
const CHECK_EVERY_S: f64 = 24.0 * 3600.0;

pub fn page() -> String {
    match REPO {
        Some(r) => format!("https://github.com/{r}/releases/latest"),
        None => concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest").into(),
    }
}

fn text(version: &str) -> Option<String> {
    let v = version.trim_matches(' ');
    let v = v.strip_prefix('v').unwrap_or(v);
    let parts: Vec<&str> = v.split('.').collect();
    if parts.is_empty()
        || parts.len() > 4
        || !parts.iter().all(|p| (1..=4).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(v.to_string())
}

pub fn numbers(version: &str) -> Option<Vec<u32>> {
    let t = text(version)?;
    let mut parts: Vec<u32> = t.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    while parts.len() > 1 && *parts.last().unwrap() == 0 {
        parts.pop();
    }
    Some(parts)
}

/// The version found, if it's newer than the one you have.
pub fn newer(found: &str, have: &str) -> Option<String> {
    match (numbers(found), numbers(have)) {
        (Some(a), Some(b)) if a > b => text(found),
        _ => None,
    }
}

/// The latest release's name, or None if there are no releases yet.
pub fn fetch() -> Result<Option<String>, String> {
    let Some(repo) = REPO else { return Ok(None) };
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let body = match crate::net::get(&url, USER_AGENT, MAX_BYTES, 20) {
        Ok(b) => b,
        Err(e) if e.contains("404") => return Ok(None),
        Err(e) => return Err(e),
    };
    let data: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let tag = data
        .get("tag_name")
        .and_then(|t| t.as_str())
        .filter(|t| numbers(t).is_some())
        .ok_or("the reply doesn't name a version")?;
    if data.get("draft") == Some(&serde_json::json!(true)) || data.get("prerelease") == Some(&serde_json::json!(true)) {
        return Err("that isn't a finished release".into());
    }
    Ok(Some(tag.to_string()))
}

#[derive(Default)]
pub struct RState {
    pub newer: Option<String>,
    pub error: Option<String>,
    pub checked: Option<f64>,
    pub checking: bool,
    pub check: bool,
    asked: bool,
}

pub struct Releases {
    pub network: bool,
    pub st: Arc<(Mutex<RState>, Condvar)>,
    started: Mutex<bool>,
}

impl Releases {
    pub fn new(network: bool, check: bool) -> Arc<Self> {
        Arc::new(Releases {
            network: network && REPO.is_some(),
            st: Arc::new((Mutex::new(RState { check, ..Default::default() }), Condvar::new())),
            started: Mutex::new(false),
        })
    }

    pub fn choose(&self, check: bool) {
        self.st.0.lock().unwrap().check = check;
        self.st.1.notify_all();
    }

    pub fn check_now(self: &Arc<Self>) {
        if !self.network {
            return;
        }
        {
            let mut s = self.st.0.lock().unwrap();
            s.asked = true;
            s.checking = true;
        }
        self.st.1.notify_all();
        self.start();
    }

    pub fn start(self: &Arc<Self>) {
        let mut st = self.started.lock().unwrap();
        if !self.network || *st {
            return;
        }
        *st = true;
        let me = self.clone();
        std::thread::Builder::new()
            .name("release".into())
            .spawn(move || {
                let mut looked: Option<f64> = None;
                loop {
                    let go = {
                        let mut s = me.st.0.lock().unwrap();
                        let due = s.check && looked.map(|l| util::mono() - l >= CHECK_EVERY_S).unwrap_or(true);
                        let go = s.asked || due;
                        if go {
                            s.asked = false;
                        }
                        go
                    };
                    if go {
                        looked = Some(util::mono());
                        me.refresh();
                    }
                    let g = me.st.0.lock().unwrap();
                    let _ = me.st.1.wait_timeout_while(g, std::time::Duration::from_secs(600), |s| !s.asked).unwrap();
                }
            })
            .ok();
    }

    pub fn refresh(&self) {
        self.st.0.lock().unwrap().checking = true;
        let r = fetch();
        let mut s = self.st.0.lock().unwrap();
        match r {
            Ok(found) => {
                s.newer = found.as_deref().and_then(|f| newer(f, VERSION));
                s.error = None;
                s.checked = Some(util::now());
                log::info!(
                    "latest release: {} (this is {VERSION}){}",
                    found.as_deref().unwrap_or("none yet"),
                    if s.newer.is_some() { ", which is newer" } else { "" }
                );
            }
            Err(e) => {
                log::info!("couldn't look for a newer version this time: {e}");
                s.error = Some(e);
            }
        }
        s.checking = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(newer("v0.3.0", "0.2.0").as_deref(), Some("0.3.0"));
        assert_eq!(newer("0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(newer("0.2.0", "0.2.0"), None);
        assert_eq!(newer("0.2", "0.2.0"), None, "a trailing .0 changes nothing");
        assert_eq!(newer("0.1.9", "0.2.0"), None);
    }

    #[test]
    fn odd_tags_are_not_versions() {
        for tag in ["", "latest", "v1.2.3-beta", "1..2", "1.2.3.4.5", "12345.1", "v 1.2"] {
            assert_eq!(numbers(tag), None, "{tag:?}");
            assert_eq!(newer(tag, "0.0.1"), None, "{tag:?}");
        }
    }
}
