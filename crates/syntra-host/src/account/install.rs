use super::*;
use ring::digest;
use serde::Deserialize;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};

const MAX_INDEX: u32 = 64 << 20;
const MAX_MANIFEST: u64 = 1 << 20;

pub(super) struct Install {
    pub version: String,
    pub builtin: String,
    pub revision: String,
}

#[derive(Deserialize)]
struct Index {
    files: Files,
}

#[derive(Deserialize)]
struct Files {
    #[serde(rename = "package.json")]
    manifest: Entry,
}

#[derive(Deserialize)]
struct Entry {
    size: u64,
    offset: String,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
}

#[derive(Deserialize)]
struct Builtin {
    revision: u64,
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn sha256(text: &str) -> String {
    hex(digest::digest(&digest::SHA256, text.as_bytes()).as_ref())
}

pub(super) fn packaged_version(archive: &Path) -> Option<String> {
    let mut file = File::open(archive).ok()?;
    let mut head = [0; 16];
    file.read_exact(&mut head).ok()?;
    let word = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (region, length) = (word(4), word(12));
    if length > MAX_INDEX || region < length {
        return None;
    }
    let index: Index = serde_json::from_reader(BufReader::new((&mut file).take(u64::from(length)))).ok()?;
    let Entry { size, offset } = index.files.manifest;
    if size > MAX_MANIFEST {
        return None;
    }
    file.seek(SeekFrom::Start(offset.parse::<u64>().ok()?.checked_add(8 + u64::from(region))?)).ok()?;
    let manifest: Manifest = serde_json::from_reader(file.take(size)).ok()?;
    let parts: Vec<_> = manifest.version.split('.').collect();
    (parts.len() == 3 && parts.iter().all(|part| !part.is_empty() && part.len() <= 6 && part.bytes().all(|byte| byte.is_ascii_digit()))).then_some(manifest.version)
}

impl Install {
    pub fn of(launch: &Launch) -> Option<Self> {
        let builtin = variable(launch, "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE")?;
        let builtin = if cfg!(windows) { builtin.replace('/', "\\") } else { builtin.to_owned() };
        let path = Path::new(&builtin);
        let version = packaged_version(&path.parent()?.parent()?.parent()?.join("app.asar"))?;
        let release: Builtin = serde_json::from_reader(BufReader::new(File::open(path).ok()?)).ok()?;
        let revision = format!("zcode-builtin:{}:{}", release.revision, sha256(&builtin));
        Some(Self { version, builtin, revision })
    }
}
