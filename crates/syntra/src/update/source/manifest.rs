use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{UnparsedPublicKey, ED25519};

pub(super) const KEY: &str = include_str!("../../../../../assets/update.pub");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    repository: String,
    commit: String,
    version: String,
    notes: String,
    archives: [Archive; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    name: String,
    size: u64,
    sha256: String,
}

pub(super) fn authenticate(mut offer: Offer, bytes: &[u8], key: &str) -> Result<Offer, Failure> {
    let envelope: Envelope = decode(bytes)?;
    let payload = STANDARD.decode(envelope.payload).map_err(|_| Failure::Signature)?;
    let signature = STANDARD.decode(envelope.signature).map_err(|_| Failure::Signature)?;
    let public = STANDARD.decode(key.trim()).map_err(|_| Failure::Verifier)?;
    UnparsedPublicKey::new(&ED25519, public).verify(&payload, &signature).map_err(|_| Failure::Signature)?;
    let manifest: Manifest = decode(&payload)?;
    if manifest.schema != "syntra-update-v1" || manifest.repository != REPO || manifest.version != offer.release.version || manifest.commit != offer.commit || !valid_digest(&manifest.commit) {
        return Err(Failure::Signature);
    }
    let mut matched = false;
    for (entry, platform) in manifest.archives.iter().zip(["windows.zip", "linux.tar.gz"]) {
        if entry.name != format!("syntra-{}-x86_64-{platform}", manifest.version) || !valid_digest(&entry.sha256) || !(1..=MAX_ARCHIVE).contains(&entry.size) {
            return Err(Failure::Invalid);
        }
        if entry.name == offer.archive {
            matched = entry.size == offer.size && entry.sha256 == offer.digest;
        }
    }
    if !matched {
        return Err(Failure::Signature);
    }
    offer.envelope = std::str::from_utf8(bytes).map_err(|_| Failure::Invalid)?.into();
    offer.release.notes = manifest.notes.trim().chars().filter(|c| !c.is_control() || matches!(c, '\t' | '\n')).take(32768).collect();
    Ok(offer)
}
