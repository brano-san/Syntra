#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use serde_json::{json, Value};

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
    assert_eq!(offer().release, Release { version: "0.10.0".into(), notes: "Details\n- New release.".into() });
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
    assert!(redirect_config(base.as_bytes()).is_ok());
    for url in [base.replace("https:", "http:"), base.replace(".com/", ".com.example/"), base.replace(&REPOSITORY_ID.to_string(), "42"), format!("{base}\"\nurl = file:///private")] {
        assert!(redirect_config(url.as_bytes()).is_err());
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

#[test]
#[ignore = "fetches the signed public Syntra release over HTTPS and requires a current system gh"]
fn verify_published_package() {
    let cancel = AtomicBool::new(false);
    let offer = check("0.0.0", &cancel).expect("GitHub metadata").expect("published release");
    assert!(check(&offer.release.version, &cancel).unwrap().is_none());
    let dest = target("published");
    let mut phases = Vec::new();
    let digest = download(&offer, &dest, &cancel, &mut |p| phases.push(p)).expect("download and verify the tag, signed digest, archive, architecture and version");
    let bytes = fs::read(&dest).unwrap();
    fs::remove_file(&dest).unwrap();
    assert_eq!(digest, <[u8; 32]>::from(Sha256::digest(&bytes)));
    assert!(matches!(phases.last(), Some(Phase::Verifying)));
    assert!(phases.contains(&Phase::Downloading { received: offer.size, total: offer.size }));
    assert!(!dest.with_extension("verify").exists());
    assert_eq!(stage_binary(&bytes, &dest, "0.0.0", &cancel), Err(Failure::Invalid));
    assert!(!dest.exists());
    let scratch = Scratch::new(&dest).unwrap();
    let archive = fetch(&offer, &cancel, &mut |_| {}).unwrap();
    check_archive(&offer, &archive).unwrap();
    write_new(&scratch.0.join("archive"), &archive, false).unwrap();
    let proofs: Proofs = decode(&metadata(&format!("attestations/sha256:{}", offer.digest), &cancel).unwrap()).unwrap();
    let mut bundle = proofs.attestations.into_iter().find(|p| p.repository_id == REPOSITORY_ID).unwrap().bundle;
    let signature = &mut bundle["dsseEnvelope"]["signatures"][0]["sig"];
    let valid = signature.as_str().unwrap();
    let first = if valid.starts_with('A') { "B" } else { "A" };
    *signature = json!(format!("{first}{}", &valid[1..]));
    assert_eq!(attest(&offer, &scratch.0, &serde_json::to_vec(&bundle).unwrap(), &cancel), Err(Failure::Signature));
}

#[test]
fn cancel_during_output_and_reject_oversized_responses() {
    let binary = std::env::current_exe().unwrap();
    let mut list = clean(&binary).unwrap();
    list.arg("--list");
    let cancel = AtomicBool::new(false);
    assert_eq!(run(&mut list, &[], 4, &cancel, Failure::Io, |_| {}), Err(Failure::Invalid));
    assert_eq!(run(&mut list, &[], MAX_METADATA, &cancel, Failure::Io, |_| cancel.store(true, Ordering::Release)), Err(Failure::Network));
}
