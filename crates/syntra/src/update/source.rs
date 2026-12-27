mod process;

use process::{clean, run, tool};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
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
    body: Option<String>,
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

fn select(current: &str, data: &[u8]) -> Result<Option<Offer>, Failure> {
    let latest: Latest = decode(data)?;
    let tag = latest.tag_name;
    let next = tag.strip_prefix('v').ok_or(Failure::Invalid)?;
    if latest.draft || latest.prerelease || latest.html_url != format!("https://github.com/{REPO}/releases/tag/{tag}") {
        return Err(Failure::Invalid);
    }
    if version(next)? <= version(current)? {
        return Ok(None);
    }
    let archive = format!("syntra-{next}-x86_64-{PLATFORM}");
    let mut matches = latest.assets.into_iter().filter(|asset| asset.name == archive);
    let asset = matches.next().ok_or(Failure::Unsupported)?;
    if matches.next().is_some() || asset.state != "uploaded" || !(1..=MAX_ARCHIVE).contains(&asset.size) || asset.browser_download_url != format!("https://github.com/{REPO}/releases/download/{tag}/{archive}") {
        return Err(Failure::Invalid);
    }
    let digest = asset.digest.as_deref().and_then(|v| v.strip_prefix("sha256:")).filter(|v| valid_digest(v)).ok_or(Failure::Invalid)?;
    let notes = latest.body.unwrap_or_default().trim().chars().filter(|c| !c.is_control() || matches!(c, '\t' | '\n')).take(32768).collect();
    Ok(Some(Offer { release: Release { version: next.into(), notes }, archive, size: asset.size, digest: digest.into(), commit: String::new() }))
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

fn curl(size: u64, seconds: u32) -> Result<std::process::Command, Failure> {
    let mut cmd = tool("curl")?;
    cmd.args(["--disable", "--silent", "--fail", "--globoff", "--proto", "=https", "--connect-timeout", "8", "--max-time"]).arg(seconds.to_string()).arg("--max-filesize").arg(size.to_string());
    Ok(cmd)
}

fn metadata(path: &str, cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let mut cmd = curl(MAX_METADATA, 20)?;
    cmd.args(["--header", "Accept: application/vnd.github+json", "--url"]).arg(format!("https://api.github.com/repos/{REPO}/{path}"));
    run(&mut cmd, &[], MAX_METADATA, cancel, Failure::Network, |_| {})
}

pub(super) fn check(current: &str, cancel: &AtomicBool) -> Result<Option<Offer>, Failure> {
    cancelled(cancel)?;
    if !cfg!(all(target_arch = "x86_64", any(windows, target_os = "linux"))) {
        return Err(Failure::Unsupported);
    }
    let Some(mut offer) = select(current, &metadata("releases/latest", cancel)?)? else { return Ok(None) };
    let tag = format!("v{}", offer.release.version);
    offer.commit = source_commit(&tag, &metadata(&format!("git/ref/tags/{tag}"), cancel)?)?;
    Ok(Some(offer))
}

fn redirect_config(response: &[u8]) -> Result<String, Failure> {
    let url = std::str::from_utf8(response).map_err(|_| Failure::Invalid)?;
    let prefix = format!("https://release-assets.githubusercontent.com/github-production-release-asset/{REPOSITORY_ID}/");
    if !url.starts_with(&prefix) || !url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'#')) {
        return Err(Failure::Invalid);
    }
    Ok(format!("url = \"{url}\"\n"))
}

fn fetch(offer: &Offer, cancel: &AtomicBool, progress: &mut dyn FnMut(Phase)) -> Result<Vec<u8>, Failure> {
    let mut head = curl(MAX_ARCHIVE, 20)?;
    let sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    head.args(["--head", "--output", sink, "--write-out", "%{redirect_url}", "--url"]).arg(format!("https://github.com/{REPO}/releases/download/v{}/{}", offer.release.version, offer.archive));
    let redirect = redirect_config(&run(&mut head, &[], 16384, cancel, Failure::Network, |_| {})?)?;
    let mut cmd = curl(offer.size, 80)?;
    cmd.args(["--config", "-"]);
    run(&mut cmd, redirect.as_bytes(), offer.size, cancel, Failure::Network, |received| progress(Phase::Downloading { received, total: offer.size }))
}

#[derive(Deserialize)]
struct Proofs {
    attestations: Vec<Proof>,
}

#[derive(Deserialize)]
struct Proof {
    repository_id: u64,
    bundle: serde_json::Value,
}

fn verify(offer: &Offer, bytes: &[u8], folder: &Path, cancel: &AtomicBool) -> Result<(), Failure> {
    let proof: Proofs = decode(&metadata(&format!("attestations/sha256:{:x}", Sha256::digest(bytes)), cancel)?)?;
    let mut bundle = Vec::new();
    for entry in proof.attestations {
        if entry.repository_id == REPOSITORY_ID && entry.bundle.is_object() {
            serde_json::to_writer(&mut bundle, &entry.bundle).map_err(|_| Failure::Invalid)?;
            bundle.push(b'\n');
        }
    }
    if bundle.is_empty() {
        return Err(Failure::Signature);
    }
    attest(offer, folder, &bundle, cancel)
}

fn attest(offer: &Offer, folder: &Path, bundle: &[u8], cancel: &AtomicBool) -> Result<(), Failure> {
    let archive = folder.join("archive");
    let proof = folder.join("proof.jsonl");
    write_new(&proof, bundle, false)?;
    let mut cmd = tool("gh")?;
    cmd.env("GH_CONFIG_DIR", folder)
        .env("HOME", folder)
        .env("USERPROFILE", folder)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .args(["attestation", "verify"])
        .arg(&archive)
        .arg("--bundle")
        .arg(&proof)
        .args(["--hostname", "github.com", "--repo", REPO, "--deny-self-hosted-runners", "--signer-workflow", "brano-san/syntra/.github/workflows/ci.yml", "--source-ref"])
        .arg(format!("refs/tags/v{}", offer.release.version))
        .arg("--source-digest")
        .arg(&offer.commit)
        .args(["--format", "json", "--jq", "[.[].verificationResult.statement.subject[]]"]);
    let output = run(&mut cmd, &[], MAX_METADATA, cancel, Failure::Signature, |_| {})?;
    let subjects: Vec<serde_json::Value> = decode(&output)?;
    if !subjects.iter().any(|subject| subject["name"] == offer.archive && subject["digest"]["sha256"] == offer.digest) {
        return Err(Failure::Signature);
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(destination: &Path) -> Result<Self, Failure> {
        if !destination.is_absolute() {
            return Err(Failure::Io);
        }
        let folder = destination.with_extension("verify");
        let create = fs::DirBuilder::new();
        #[cfg(target_os = "linux")]
        let mut create = create;
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::DirBuilderExt;
            create.mode(0o700);
        }
        create.create(&folder).map_err(|_| Failure::Io)?;
        Ok(Self(folder))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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

fn extract(offer: &Offer, archive: &Path, cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    let mut cmd = tool("tar")?;
    if cfg!(windows) {
        cmd.arg("-xOf").arg(archive).arg("syntra.exe");
    } else {
        cmd.arg("-xzOf").arg(archive).arg(format!("syntra-{}-x86_64-linux/bin/syntra", offer.release.version));
    }
    let bytes = run(&mut cmd, &[], MAX_BINARY, cancel, Failure::Invalid, |_| {})?;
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
        let mut cmd = clean(destination)?;
        cmd.arg("--version");
        let version = run(&mut cmd, &[], 256, cancel, Failure::Invalid, |_| {})?;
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
    let scratch = Scratch::new(destination)?;
    progress(Phase::Downloading { received: 0, total: offer.size });
    let bytes = fetch(offer, cancel, progress)?;
    cancelled(cancel)?;
    progress(Phase::Verifying);
    check_archive(offer, &bytes)?;
    let archive = scratch.0.join("archive");
    write_new(&archive, &bytes, false)?;
    #[cfg(windows)]
    let _locked = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(1).open(&archive).map_err(|_| Failure::Io)?
    };
    verify(offer, &bytes, &scratch.0, cancel)?;
    drop(bytes);
    let binary = extract(offer, &archive, cancel)?;
    stage_binary(&binary, destination, &offer.release.version, cancel)
}

#[cfg(test)]
mod tests;
