#![allow(clippy::unwrap_used)]
use super::*;
use std::cell::Cell;
use syntra_core::update::Request;
use crate::update::staged_phase;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;

struct Fixture {
    folder: PathBuf,
    offer: Offer,
    key: String,
}

impl Fixture {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("syntra-updates-{:032x}", files::nonce().unwrap()));
        let version = "1.0.0";
        let digest = format!("{:x}", Sha256::digest(b"abc"));
        let commit = "b".repeat(64);
        let archives = ["windows.zip", "linux.tar.gz"].map(|platform| json!({"name":format!("syntra-{version}-x86_64-{platform}"), "sha256":digest,"size":3}));
        let body = serde_json::to_vec(&json!({"schema":"syntra-update-v1","repository":REPO,"version":version,"commit":commit,"notes":"fixture","archives":archives})).unwrap();
        let signer = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let envelope = json!({"payload":STANDARD.encode(&body),"signature":STANDARD.encode(signer.sign(&body).as_ref())}).to_string();
        let offer = Offer { release: Release { version: version.into(), notes: String::new() }, archive: format!("syntra-{version}-x86_64-{PLATFORM}"), size: 3, digest, commit, envelope };
        Self { folder, offer, key: STANDARD.encode(signer.public_key().as_ref()) }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.folder.parent() == Some(std::env::temp_dir().as_path()) && self.folder.file_name().unwrap().to_string_lossy().starts_with("syntra-updates-") {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

#[test]
fn one_transfer_across_busy_restart_and_retry_with_verified_identity() {
    let fixture = Fixture::new();
    let cache = Cache::open(&fixture.folder).unwrap();
    assert!(matches!(Cache::open(&fixture.folder), Err(Failure::Busy)));
    let cancel = AtomicBool::new(false);
    let count = Cell::new(0);
    let fetch = |offset| {
        assert_eq!(offset, 0);
        count.set(count.get() + 1);
        Ok((false, b"abc".as_slice()))
    };
    let mut job = Job::new(&fixture.offer);
    let payload = |cache: &Cache, job: &mut Job| cache.payload(&fixture.offer, &cancel, &mut |_| {}, fetch, job).unwrap();
    assert_eq!(payload(&cache, &mut job), b"abc");
    job.step = Step::Prepare;
    job.failure = Some(Failure::Busy);
    cache.save(&job).unwrap();
    drop(cache);
    let cache = Cache::open(&fixture.folder).unwrap();
    let mut job = cache.load().unwrap().unwrap();
    assert_eq!(job.failure, Some(Failure::Busy));
    assert_eq!(staged_phase(Some(&cache), Request::Install), Phase::Failed(Failure::Save));
    assert!(job.authenticate("0.6.0", &fixture.key).unwrap().is_some());
    assert!(job.authenticate("1.0.0", &fixture.key).unwrap().is_none());
    assert!(cache.recover().is_err());
    assert_eq!(payload(&cache, &mut job), b"abc");
    job.step = Step::Ready;
    job.failure = None;
    cache.save(&job).unwrap();
    assert_eq!(staged_phase(Some(&cache), Request::Download), Phase::Ready);
    assert!(!cache.load().unwrap().unwrap().scheduled);
    assert_eq!(staged_phase(Some(&cache), Request::Install), Phase::Scheduled);
    drop(cache);
    let cache = Cache::open(&fixture.folder).unwrap();
    let mut job = cache.load().unwrap().unwrap();
    assert!(job.scheduled);
    assert_eq!(payload(&cache, &mut job), b"abc");
    assert_eq!(count.get(), 1);
    job.digest = "d".repeat(64);
    assert!(job.authenticate("0.6.0", &fixture.key).is_err());
    assert_eq!(staged_phase(Some(&cache), Request::CancelPlan), Phase::Ready);
    assert!(!cache.load().unwrap().unwrap().scheduled);
}

#[test]
fn range_resume_fallback_corruption_and_locked_promotion() {
    let fixture = Fixture::new();
    let offer = &fixture.offer;
    let cache = Cache::open(&fixture.folder).unwrap();
    let cancel = AtomicBool::new(false);
    let mut job = Job::new(offer);
    let mut fetch = |want, resumed, bytes: &'static [u8]| {
        cache.payload(
            offer,
            &cancel,
            &mut |_| {},
            |offset| {
                assert_eq!(offset, want);
                Ok((resumed, bytes))
            },
            &mut job,
        )
    };
    assert_eq!(fetch(0, false, b"a"), Err(Failure::Network));
    assert_eq!(fetch(1, true, b"bc").unwrap(), b"abc");
    let file = cache.root.join(format!("{}.package", offer.digest));
    fs::write(&file, b"bad").unwrap();
    assert_eq!(fetch(0, false, b"ab"), Err(Failure::Network));
    assert_eq!(fetch(2, false, b"bad"), Err(Failure::Invalid));
    assert_eq!(fetch(0, false, b"abc").unwrap(), b"abc");
    #[cfg(windows)]
    {
        let held = files::lock_file(&file).unwrap();
        assert_eq!(fetch(0, false, b""), Err(Failure::Busy));
        drop(held);
        assert_eq!(fetch(0, false, b"").unwrap(), b"abc");
    }
}

#[test]
#[ignore = "downloads one signed public package to a disposable cache"]
fn published_payload_survives_reopen_without_another_request() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let offer = check("0.0.0", &cancel).unwrap().unwrap();
    let calls = Cell::new(0);
    let fetch = |offset| {
        calls.set(calls.get() + 1);
        network::transfer(&offer, offset, &cancel)
    };
    let cache = Cache::open(&fixture.folder).unwrap();
    let mut job = Job::new(&offer);
    let archive = cache.payload(&offer, &cancel, &mut |_| {}, fetch, &mut job).unwrap();
    let binary = extract(&offer, &archive, &cancel).unwrap();
    let candidate = fixture.folder.join(format!("candidate{}", std::env::consts::EXE_SUFFIX));
    stage_binary(&binary, &candidate, &offer.release.version, &cancel).unwrap();
    job.step = Step::Prepare;
    job.failure = Some(Failure::Busy);
    cache.save(&job).unwrap();
    drop(cache);
    let cache = Cache::open(&fixture.folder).unwrap();
    let mut job = cache.load().unwrap().unwrap();
    let recovered = job.authenticate("0.0.0", manifest::KEY).unwrap().unwrap();
    let cached = cache.payload(&recovered, &cancel, &mut |_| {}, fetch, &mut job).unwrap();
    assert_eq!(calls.get(), 1);
    assert!(archive == cached);
    println!("signed Syntra {}, requests {}, transferred {}, additional bytes 0", offer.release.version, calls.get(), archive.len());
}

#[test]
fn insufficient_storage_keeps_the_prefix_without_reporting_completion() {
    struct FullDisk(Vec<u8>);
    impl Write for FullDisk {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                self.0.extend_from_slice(&data[..1]);
                return Ok(1);
            }
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut disk = FullDisk(Vec::new());
    let cancel = AtomicBool::new(false);
    let mut phases = vec![];
    assert_eq!(transfer_into(b"abc".as_slice(), &mut disk, 0, 3, &cancel, &mut |phase| phases.push(phase)), Err(Failure::Io));
    assert!(phases.is_empty());
    assert_eq!(disk.0, b"a");
    transfer_into(b"bc".as_slice(), &mut disk.0, 1, 3, &cancel, &mut |phase| phases.push(phase)).unwrap();
    assert_eq!(disk.0, b"abc");
}
