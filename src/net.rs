//! HTTPS downloads (the ship list, the hangar's timings, the release check). Small files only.
use std::io::Read;
use std::time::Duration;

/// GET a URL, at most `max` bytes. Errors are text, for the log.
pub fn get(url: &str, user_agent: &str, max: usize, timeout_s: u64) -> Result<Vec<u8>, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_s))
        .tls_connector(std::sync::Arc::new(tls))
        .try_proxy_from_env(false)
        .build();
    let reply = agent.get(url).set("User-Agent", user_agent).call().map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    reply.into_reader().take(max as u64 + 1).read_to_end(&mut body).map_err(|e| e.to_string())?;
    if body.len() > max {
        return Err("it's too big".into());
    }
    Ok(body)
}
