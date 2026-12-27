use super::*;
use std::time::Duration;
use ureq::{tls::TlsConfig, Agent};

fn agent(seconds: u64) -> Agent {
    #[expect(deprecated, reason = "Use one ring backend for TLS and Ed25519 without adding a second native crypto library")]
    let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into()).build();
    Agent::config_builder()
        .tls_config(tls)
        .user_agent(concat!("Syntra/", env!("CARGO_PKG_VERSION")))
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(Duration::from_secs(seconds)))
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(Duration::from_secs(8)))
        .build()
        .new_agent()
}

fn get(client: &Agent, url: &str, cancel: &AtomicBool) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    cancelled(cancel)?;
    client.get(url).header("Accept-Encoding", "identity").call().map_err(|_| Failure::Network)
}

fn body(mut response: ureq::http::Response<ureq::Body>, max: u64, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, Failure> {
    if response.status() != 200 || response.headers().get("content-length").is_some_and(|s| s.to_str().ok().and_then(|v| v.parse::<u64>().ok()).is_none_or(|v| v > max)) {
        return Err(Failure::Invalid);
    }
    bounded(response.body_mut().as_reader(), max, cancel, Failure::Network, progress)
}

pub(super) fn metadata(path: &str, cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let response = get(&agent(20), &format!("https://api.github.com/repos/{REPO}/{path}"), cancel)?;
    body(response, MAX_METADATA, cancel, &mut |_| {})
}

pub(super) fn redirect(url: &str) -> Result<&str, Failure> {
    let prefix = format!("https://release-assets.githubusercontent.com/github-production-release-asset/{REPOSITORY_ID}/");
    if !url.starts_with(&prefix) || url.len() > 16384 || !url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'#')) {
        return Err(Failure::Invalid);
    }
    Ok(url)
}

pub(super) fn asset(version: &str, name: &str, max: u64, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, Failure> {
    // A release can take several minutes over a slow connection. Keep the
    // short per-read deadline and cancellation checks even for large archives.
    let client = agent(if max <= MAX_METADATA { 20 } else { 15 * 60 });
    let url = format!("https://github.com/{REPO}/releases/download/v{version}/{name}");
    let response = get(&client, &url, cancel)?;
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return Err(Failure::Invalid);
    }
    let location = response.headers().get("location").and_then(|h| h.to_str().ok()).ok_or(Failure::Invalid)?;
    body(get(&client, redirect(location)?, cancel)?, max, cancel, progress)
}
