#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{Ed25519KeyPair, KeyPair};

fn response() -> Value {
    let name = format!("syntra-0.10.0-x86_64-{PLATFORM}");
    json!({
        "tag_name":"v0.10.0", "html_url":format!("https://github.com/{REPO}/releases/tag/v0.10.0"),
        "draft":false,"prerelease":false,"body":"Details\r\n- New release.\n",
        "assets":[{"name":name, "state":"uploaded","size":3, "digest":format!("sha256:{:x}", Sha256::digest(b"abc")),
            "browser_download_url":format!("https://github.com/{REPO}/releases/download/v0.10.0/{name}")}]
    })
}

fn offer() -> Offer {
    let mut offer = select("0.9.9", response().to_string().as_bytes()).unwrap().unwrap();
    offer.commit = "a".repeat(64);
    offer
}

#[test]
fn only_a_newer_stable_release_is_offered() {
    assert_eq!(offer().release, Release { version: "0.10.0".into(), notes: String::new() });
    for current in ["0.10.0", "0.11.0", "1.0.0"] {
        assert!(select(current, response().to_string().as_bytes()).unwrap().is_none());
    }
    for value in ["", "1", "1.0", "+1.2.3", "1.2.3-rc1", "1.2.3+build", "1.2.03", "1.2.3.4", "1.2.3/../", "4294967296.1.1"] {
        assert_eq!(version(value), Err(Failure::Invalid));
    }
    for (field, value) in [("draft", json!(true)), ("prerelease", json!(true)), ("html_url", json!("https://github.com/other/syntra")), ("tag_name", json!("v1.0.0-beta"))] {
        let mut data = response();
        data[field] = value;
        assert!(select("0.9.9", data.to_string().as_bytes()).is_err());
    }
}

#[test]
fn repository_case_can_change_but_release_paths_are_exact() {
    let data = response().to_string().replace(REPO, "brano-san/Syntra");
    assert!(select("0.9.9", data.as_bytes()).unwrap().is_some());
    for (from, to) in [("brano-san/", "other/"), ("tag/v", "tag/V"), ("download/v", "download/V"), ("/syntra-0.", "/Syntra-0.")] {
        assert!(select("0.9.9", data.replace(from, to).as_bytes()).is_err());
    }
}

#[test]
fn wrong_architecture_ambiguous_or_untrusted_packages_are_not_offered() {
    for (field, value) in [
        ("name", json!("syntra-0.10.0-aarch64-windows.zip")),
        ("name", json!("syntra-0.9.9-x86_64-windows.zip")),
        ("browser_download_url", json!("https://other.invalid/syntra.zip")),
        ("state", json!("new")),
        ("size", json!(0)),
        ("size", json!(MAX_ARCHIVE + 1)),
        ("digest", json!("sha256:unknown")),
        ("digest", Value::Null),
    ] {
        let mut data = response();
        data["assets"][0][field] = value;
        assert!(select("0.9.9", data.to_string().as_bytes()).is_err());
    }
    let mut data = response();
    let duplicate = data["assets"][0].clone();
    data["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(select("0.9.9", data.to_string().as_bytes()).is_err());
    for bytes in [b"abc".as_slice(), b"ab", b"abd", b"abcd"] {
        assert_eq!(check_archive(&offer(), bytes).is_ok(), bytes == b"abc");
    }
}

#[test]
fn commit_and_redirect_must_belong_to_this_release() {
    let mut tag = json!({"ref":"refs/tags/v1.0.0","object":{"type":"commit","sha":"b".repeat(64)}});
    assert_eq!(source_commit("v1.0.0", tag.to_string().as_bytes()).unwrap(), "b".repeat(64));
    assert!(source_commit("v2.0.0", tag.to_string().as_bytes()).is_err());
    tag["object"]["type"] = json!("tree");
    assert!(source_commit("v1.0.0", tag.to_string().as_bytes()).is_err());
    let base = format!("https://release-assets.githubusercontent.com/github-production-release-asset/{REPOSITORY_ID}/file");
    assert!(network::redirect(&base).is_ok());
    for url in [base.replace("https:", "http:"), base.replace(".com/", ".com.example/"), base.replace(&REPOSITORY_ID.to_string(), "42"), format!("{base}\"\nurl = file:///private")] {
        assert!(network::redirect(&url).is_err());
    }
}

#[test]
fn platform_headers_must_match_the_selected_architecture() {
    let mut bytes = vec![0; 65536];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 128;
    bytes[128..134].copy_from_slice(b"PE\0\0\x64\x86");
    bytes[152..154].copy_from_slice(b"\x0b\x02");
    assert!(matches_machine(&bytes, true));
    assert!(!matches_machine(&bytes, false));
    bytes[132..134].copy_from_slice(b"\x64\xaa");
    assert!(!matches_machine(&bytes, true));
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..20].copy_from_slice(b"\x03\x00\x3e\x00");
    assert!(matches_machine(&bytes, false));
    assert!(!matches_machine(&bytes, true));
    bytes[18] = 183;
    assert!(!matches_machine(&bytes, false));
    assert!(!matches_machine(&bytes[..100], false));
}

fn target(name: &str) -> PathBuf {
    std::env::temp_dir().canonicalize().unwrap().join(format!("syntra-source-{}-{name}.exe", std::process::id()))
}

#[test]
fn cancellation_and_existing_destinations_never_delete_user_files() {
    let dest = target("existing");
    write_new(&dest, b"existing", false).unwrap();
    let cancel = AtomicBool::new(true);
    assert_eq!(download(&offer(), &dest, &cancel, &mut |_| {}), Err(Failure::Network));
    assert!(check("0.9.9", &cancel).is_err());
    cancel.store(false, Ordering::Release);
    assert_eq!(stage_binary(b"new", &dest, "1.0.0", &cancel), Err(Failure::Io));
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
    fs::remove_file(dest).unwrap();
}

fn payload() -> Value {
    let offer = offer();
    let archives = ["windows.zip", "linux.tar.gz"].map(|platform| {
        json!({
            "name":format!("syntra-0.10.0-x86_64-{platform}"),"size":offer.size,"sha256":offer.digest
        })
    });
    json!({"schema":"syntra-update-v1","repository":REPO,"version":"0.10.0","commit":offer.commit,"notes":"Signed notes.\r\n","archives":archives})
}

fn signed(key: &Ed25519KeyPair, value: &Value) -> Vec<u8> {
    let data = serde_json::to_vec(value).unwrap();
    let signature = key.sign(&data);
    serde_json::to_vec(&json!({"payload":STANDARD.encode(&data),"signature":STANDARD.encode(signature.as_ref())})).unwrap()
}

#[test]
fn signed_manifest_binds_repository_commit_notes_version_and_both_packages() {
    let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let public = STANDARD.encode(key.public_key().as_ref());
    let bytes = signed(&key, &payload());
    let verified = manifest::authenticate(offer(), &bytes, &public).unwrap();
    assert_eq!(verified.release.notes, "Signed notes.");
    assert_eq!(STANDARD.decode(manifest::KEY.trim()).unwrap().len(), 32);
    assert_eq!(manifest::authenticate(offer(), &bytes, manifest::KEY).unwrap_err(), Failure::Signature);
    let mut envelope: Value = serde_json::from_slice(&bytes).unwrap();
    for field in ["signature", "payload"] {
        let old = envelope[field].clone();
        let mut bad = STANDARD.decode(old.as_str().unwrap()).unwrap();
        bad[0] ^= 1;
        envelope[field] = json!(STANDARD.encode(bad));
        assert_eq!(manifest::authenticate(offer(), &serde_json::to_vec(&envelope).unwrap(), &public).unwrap_err(), Failure::Signature);
        envelope[field] = old;
    }
    for (field, value) in [("schema", "other"), ("repository", "other/syntra"), ("version", "0.1.0"), ("commit", &"b".repeat(64))] {
        let mut wrong = payload();
        wrong[field] = json!(value);
        assert!(manifest::authenticate(offer(), &signed(&key, &wrong), &public).is_err());
    }
    for (field, value) in [("name", json!("syntra.exe")), ("size", json!(4)), ("sha256", json!("0".repeat(64)))] {
        let mut wrong = payload();
        wrong["archives"][if cfg!(windows) { 0 } else { 1 }][field] = value;
        assert!(manifest::authenticate(offer(), &signed(&key, &wrong), &public).is_err());
    }
    assert!(manifest::authenticate(offer(), &bytes[..bytes.len() - 3], &public).is_err());
}

#[test]
fn cancellation_and_size_limits_apply_to_streaming_and_decompression() {
    let bytes = vec![42; 65536];
    let cancel = AtomicBool::new(false);
    assert_eq!(bounded(bytes.as_slice(), 100, &cancel, Failure::Network, &mut |_| {}), Err(Failure::Invalid));
    assert_eq!(bounded(bytes.as_slice(), MAX_ARCHIVE, &cancel, Failure::Network, &mut |_| cancel.store(true, Ordering::Release)), Err(Failure::Network));
    cancel.store(false, Ordering::Release);
    assert!(extract(&offer(), &bytes, &cancel).is_err());
    assert!(read_binary(bytes.as_slice(), &cancel).is_err());
}

fn exercise(offer: &Offer, archive: &[u8]) {
    let cancel = AtomicBool::new(false);
    check_archive(offer, archive).unwrap();
    let bytes = extract(offer, archive, &cancel).unwrap();
    let dest = target("published");
    let digest = stage_binary(&bytes, &dest, &offer.release.version, &cancel).unwrap();
    assert_eq!(digest, <[u8; 32]>::from(Sha256::digest(fs::read(&dest).unwrap())));
    fs::remove_file(&dest).unwrap();
    assert_eq!(stage_binary(&bytes, &dest, "0.0.0", &cancel), Err(Failure::Invalid));
    assert!(!dest.exists());
}

#[test]
#[ignore = "uses the public GitHub release over HTTPS"]
fn verify_published_package() {
    let cancel = AtomicBool::new(false);
    let latest = metadata("releases/latest", &cancel).unwrap();
    let mut offer = select("0.0.0", &latest).unwrap().unwrap();
    assert!(check(&offer.release.version, &cancel).unwrap().is_none());
    if offer.release.version == "0.1.0" {
        let expected = if cfg!(windows) { "6969866563d821ba2c928ebe319c0dcdab90fc4f4e4f1c85df0ad7f7523d4c6f" } else { "b14c23b2f5c9f6d205a74855f633ddc92ad68fec55ba6f34a9b1457045884c7b" };
        assert_eq!(offer.digest, expected);
    } else {
        offer = check("0.1.0", &cancel).unwrap().unwrap();
    }
    let mut progress = 0;
    let archive = network::asset(&offer.release.version, &offer.archive, offer.size, &cancel, &mut |size| progress = size).unwrap();
    assert_eq!(progress, offer.size);
    exercise(&offer, &archive);
}

#[test]
#[ignore = "requires a private release fixture generated with the workflow signer"]
fn verify_workflow_fixture() {
    let root = PathBuf::from(std::env::var_os("SYNTRA_TEST_SIGNED_DIR").unwrap());
    let data = fs::read(root.join("release.json")).unwrap();
    let mut offer = select("0.0.0", &data).unwrap().unwrap();
    offer.commit = fs::read_to_string(root.join("commit")).unwrap().trim().into();
    let envelope = fs::read(root.join("packages/latest.json")).unwrap();
    let public = fs::read_to_string(root.join("assets/update.pub")).unwrap();
    let verified = manifest::authenticate(offer.clone(), &envelope, &public).unwrap();
    assert!(!verified.release.notes.is_empty());
    assert!(manifest::authenticate(offer, &envelope, manifest::KEY).is_err());
    let mut bytes = fs::read(root.join("packages").join(&verified.archive)).unwrap();
    exercise(&verified, &bytes);
    bytes[10] ^= 1;
    assert_eq!(check_archive(&verified, &bytes), Err(Failure::Invalid));
}
