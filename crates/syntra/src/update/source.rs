mod manifest;
mod network;
mod process;

use network::metadata;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use syntra_core::update::{Failure, Phase, Release};

const REPO: &str = "brano-san/syntra";
const REPOSITORY_ID: u64 = 1512388304;
const MAX_METADATA: u64 = 1 << 20;
const MAX_ARCHIVE: u64 = 64 << 20;
const MAX_BINARY: u64 = 128 << 20;
const PLATFORM: &str = if cfg!(windows) { "windows.zip" } else { "linux.tar.gz" };

#[derive(Clone, Debug)]
pub(super) struct Offer {
    pub(super) release: Release,
    archive: String,
    size: u64,
    digest: String,
    commit: String,
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Tag {
    #[serde(rename = "ref")]
    reference: String,
    object: Commit,
}

#[derive(Deserialize)]
struct Commit {
    #[serde(rename = "type")]
    kind: String,
    sha: String,
}

fn version(text: &str) -> Result<[u32; 3], Failure> {
    let mut parts = text.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next().ok_or(Failure::Invalid)?;
        *number = part.parse().map_err(|_| Failure::Invalid)?;
        if number.to_string() != part {
            return Err(Failure::Invalid);
        }
    }
    if parts.next().is_some() {
        return Err(Failure::Invalid);
    }
    Ok(numbers)
}

fn valid_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Failure> {
    if bytes.len() as u64 > MAX_METADATA {
        return Err(Failure::Invalid);
    }
    serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)
}

fn release_url(url: &str, path: &str) -> bool {
    url.strip_prefix("https://github.com/").and_then(|s| s.split_once("/releases/")).is_some_and(|(repo, tail)| repo.eq_ignore_ascii_case(REPO) && tail == path)
}

fn select(current: &str, data: &[u8]) -> Result<Option<Offer>, Failure> {
    let latest: Latest = decode(data)?;
    let tag = latest.tag_name;
    let next = tag.strip_prefix('v').ok_or(Failure::Invalid)?;
    if latest.draft || latest.prerelease || !release_url(&latest.html_url, &format!("tag/{tag}")) {
        return Err(Failure::Invalid);
    }
    if version(next)? <= version(current)? {
        return Ok(None);
    }
    let archive = format!("syntra-{next}-x86_64-{PLATFORM}");
    let mut matches = latest.assets.into_iter().filter(|asset| asset.name == archive);
    let asset = matches.next().ok_or(Failure::Unsupported)?;
    if matches.next().is_some() || asset.state != "uploaded" || !(1..=MAX_ARCHIVE).contains(&asset.size) || !release_url(&asset.browser_download_url, &format!("download/{tag}/{archive}")) {
        return Err(Failure::Invalid);
    }
    let digest = asset.digest.as_deref().and_then(|v| v.strip_prefix("sha256:")).filter(|v| valid_digest(v)).ok_or(Failure::Invalid)?;
    Ok(Some(Offer { release: Release { version: next.into(), notes: String::new() }, archive, size: asset.size, digest: digest.into(), commit: String::new() }))
}

fn source_commit(tag: &str, data: &[u8]) -> Result<String, Failure> {
    let reference: Tag = decode(data)?;
    if reference.reference != format!("refs/tags/{tag}") || reference.object.kind != "commit" || !valid_digest(&reference.object.sha) {
        return Err(Failure::Invalid);
    }
    Ok(reference.object.sha)
}

fn cancelled(cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Acquire) {
        Err(Failure::Network)
    } else {
        Ok(())
    }
}

pub(super) fn check(current: &str, cancel: &AtomicBool) -> Result<Option<Offer>, Failure> {
    cancelled(cancel)?;
    if !cfg!(all(target_arch = "x86_64", any(windows, target_os = "linux"))) {
        return Err(Failure::Unsupported);
    }
    let Some(mut offer) = select(current, &metadata("releases/latest", cancel)?)? else { return Ok(None) };
    let tag = format!("v{}", offer.release.version);
    offer.commit = source_commit(&tag, &metadata(&format!("git/ref/tags/{tag}"), cancel)?)?;
    let envelope = network::asset(&offer.release.version, "latest.json", MAX_METADATA, cancel, &mut |_| {})?;
    manifest::authenticate(offer, &envelope, manifest::KEY).map(Some)
}

fn bounded(mut reader: impl Read, limit: u64, cancel: &AtomicBool, error: Failure, progress: &mut dyn FnMut(u64)) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    let mut buf = [0; 32768];
    loop {
        cancelled(cancel)?;
        let n = reader.read(&mut buf).map_err(|_| error)?;
        if n == 0 {
            return Ok(bytes);
        }
        if (bytes.len() + n) as u64 > limit {
            return Err(Failure::Invalid);
        }
        bytes.try_reserve(n).map_err(|_| Failure::Io)?;
        bytes.extend_from_slice(&buf[..n]);
        progress(bytes.len() as u64);
    }
}

fn write_new(path: &Path, bytes: &[u8], executable: bool) -> Result<(), Failure> {
    let mut options = fs::OpenOptions::new();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if executable { 0o700 } else { 0o600 });
    }
    let mut file = options.write(true).create_new(true).open(path).map_err(|_| Failure::Io)?;
    let result = file.write_all(bytes).and_then(|_| if executable { file.sync_all() } else { Ok(()) });
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(Failure::Io);
    }
    Ok(())
}

fn matches_machine(bytes: &[u8], windows: bool) -> bool {
    if !(65536..=MAX_BINARY as usize).contains(&bytes.len()) {
        return false;
    }
    if windows {
        if !bytes.starts_with(b"MZ") {
            return false;
        }
        let Ok(offset) = <[u8; 4]>::try_from(&bytes[60..64]) else { return false };
        let Some(header) = bytes.get(u32::from_le_bytes(offset) as usize..) else { return false };
        header.starts_with(b"PE\0\0\x64\x86") && header.get(24..26) == Some(b"\x0b\x02")
    } else {
        bytes.starts_with(b"\x7fELF\x02\x01\x01") && matches!(&bytes[16..20], b"\x02\x00\x3e\x00" | b"\x03\x00\x3e\x00")
    }
}

#[cfg(windows)]
fn extract(_offer: &Offer, archive: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|_| Failure::Invalid)?;
    let entry = zip.by_name("syntra.exe").map_err(|_| Failure::Invalid)?;
    if !entry.is_file() || entry.encrypted() {
        return Err(Failure::Invalid);
    }
    read_binary(entry, cancel)
}

#[cfg(target_os = "linux")]
fn extract(offer: &Offer, archive: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let name = format!("syntra-{}-x86_64-linux/bin/syntra", offer.release.version);
    let decoder = flate2::read::GzDecoder::new(archive).take(MAX_BINARY + (16 << 20));
    let mut tar = tar::Archive::new(decoder);
    let mut binary = None;
    for entry in tar.entries().map_err(|_| Failure::Invalid)? {
        cancelled(cancel)?;
        let entry = entry.map_err(|_| Failure::Invalid)?;
        if entry.path_bytes().as_ref() == name.as_bytes() {
            if binary.is_some() || !entry.header().entry_type().is_file() {
                return Err(Failure::Invalid);
            }
            binary = Some(read_binary(entry, cancel)?);
        }
    }
    binary.ok_or(Failure::Invalid)
}

fn read_binary(reader: impl Read, cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let bytes = bounded(reader, MAX_BINARY, cancel, Failure::Invalid, &mut |_| {})?;
    if !matches_machine(&bytes, cfg!(windows)) {
        return Err(Failure::Invalid);
    }
    Ok(bytes)
}

fn check_archive(offer: &Offer, archive: &[u8]) -> Result<(), Failure> {
    if archive.len() as u64 != offer.size || format!("{:x}", Sha256::digest(archive)) != offer.digest {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn stage_binary(bytes: &[u8], destination: &Path, expected: &str, cancel: &AtomicBool) -> Result<[u8; 32], Failure> {
    cancelled(cancel)?;
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    write_new(destination, bytes, true)?;
    let result = (|| {
        let version = process::version(destination, cancel)?;
        let reported = std::str::from_utf8(&version).map_err(|_| Failure::Invalid)?;
        if reported.trim_end_matches(['\r', '\n']) != format!("Syntra {expected}") {
            return Err(Failure::Invalid);
        }
        Ok(digest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

pub(super) fn download(offer: &Offer, destination: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(Phase)) -> Result<[u8; 32], Failure> {
    cancelled(cancel)?;
    version(&offer.release.version)?;
    if offer.archive != format!("syntra-{}-x86_64-{PLATFORM}", offer.release.version) || !valid_digest(&offer.commit) || !valid_digest(&offer.digest) || !(1..=MAX_ARCHIVE).contains(&offer.size) {
        return Err(Failure::Invalid);
    }
    if !destination.is_absolute() {
        return Err(Failure::Io);
    }
    progress(Phase::Downloading { received: 0, total: offer.size });
    let bytes = network::asset(&offer.release.version, &offer.archive, offer.size, cancel, &mut |received| progress(Phase::Downloading { received, total: offer.size }))?;
    cancelled(cancel)?;
    progress(Phase::Verifying);
    check_archive(offer, &bytes)?;
    let binary = extract(offer, &bytes, cancel)?;
    drop(bytes);
    stage_binary(&binary, destination, &offer.release.version, cancel)
}

#[cfg(test)]
mod tests;
