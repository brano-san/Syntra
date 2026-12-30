#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn review_timeout_preserves_last_good_path_and_cold_fallback_does_not_block_git_again() {
    let cache = SearchPaths::default();
    let (fallback, _) = cache.get(false, || None);
    let reads = AtomicUsize::new(0);
    let unexpected = || {
        reads.fetch_add(1, Ordering::SeqCst);
        None
    };
    assert_eq!(cache.get(false, unexpected), (fallback, false));
    assert_eq!(cache.get(true, || Some("good".into())), ("good".into(), true));
    assert_eq!(cache.get(true, || None), ("good".into(), true));
    assert_eq!(cache.get(false, unexpected), ("good".into(), false));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[test]
fn review_parallel_starts_use_one_profile_and_checks_never_switch_cli() {
    let root = env::temp_dir().join(format!("syntra-choices-{}", std::process::id()));
    let good = root.join("good");
    let old = root.join("old");
    let name = format!("claude{}", env::consts::EXE_SUFFIX);
    for dir in [&good, &old] {
        fs::create_dir_all(dir).unwrap();
        #[cfg(unix)]
        fs::copy("/bin/echo", dir.join(&name)).unwrap();
        #[cfg(windows)]
        fs::write(dir.join(&name), []).unwrap();
    }
    let cache = SearchPaths::default();
    let reads = AtomicUsize::new(0);
    let launch = Launch { program: Program::Named("claude".into()), cwd: root.to_str().unwrap().into(), args: vec![], env: vec![] };
    let resolve = |refresh, source: Option<&Path>| {
        let read = || {
            reads.fetch_add(1, Ordering::SeqCst);
            source.map(|p| p.to_str().unwrap().into())
        };
        prepare_with(&mut launch.clone(), &cache, refresh, read, Some(root.clone())).map(PathBuf::from)
    };
    assert_eq!(resolve(false, Some(&good)).unwrap(), good.join(&name));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert_eq!(resolve(false, Some(&old)).unwrap(), good.join(&name)));
        }
    });
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(resolve(true, None).unwrap(), good.join(&name));
    assert_eq!(resolve(true, Some(&old)).unwrap(), good.join(&name));
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    fs::remove_file(good.join(&name)).unwrap();
    assert_eq!(resolve(false, Some(&old)).unwrap_err().kind, HostErrorKind::NotFound);
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    fs::remove_dir_all(root).unwrap();
}
