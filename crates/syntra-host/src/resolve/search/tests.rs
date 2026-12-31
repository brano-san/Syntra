#![allow(clippy::unwrap_used)]
use super::*;
use super::discovery::places;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn review_timeout_preserves_last_good_path_and_cold_fallback_does_not_block_git_again() {
    let cache = SearchPaths::default();
    let (fallback, _) = cache.get(false, || None);
    assert!(fallback.fallback);
    let reads = AtomicUsize::new(0);
    let unexpected = || {
        reads.fetch_add(1, Ordering::SeqCst);
        None
    };
    assert_eq!(cache.get(false, unexpected), (fallback, false));
    let good = CachedPath { value: "good".into(), fallback: false };
    assert_eq!(cache.get(true, || Some("good".into())), (good.clone(), true));
    assert_eq!(cache.get(true, || None), (good.clone(), true));
    assert_eq!(cache.get(false, unexpected), (good, false));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

fn fake_cli(dir: &Path) -> PathBuf {
    let file = dir.join(format!("claude{}", env::consts::EXE_SUFFIX));
    fs::create_dir_all(dir).unwrap();
    #[cfg(unix)]
    fs::copy("/bin/echo", &file).unwrap();
    #[cfg(windows)]
    fs::write(&file, []).unwrap();
    file
}

fn claude(cwd: &Path) -> Launch {
    Launch { program: Program::Named("claude".into()), cwd: cwd.to_str().unwrap().into(), args: vec![], env: vec![] }
}

#[test]
fn followup_parallel_starts_keep_cli_and_explicit_check_replaces_missing_file() {
    let root = env::temp_dir().join(format!("syntra-choices-{}", std::process::id()));
    let good = root.join("good");
    let old = root.join("old");
    let chosen = fake_cli(&good);
    let alternate = fake_cli(&old);
    let cache = SearchPaths::default();
    let reads = AtomicUsize::new(0);
    let launch = claude(&root);
    let resolve = |refresh, source: Option<&Path>| {
        let read = || {
            reads.fetch_add(1, Ordering::SeqCst);
            source.map(|p| p.to_str().unwrap().into())
        };
        prepare_with(&mut launch.clone(), &cache, refresh, read, &places(&root)).map(PathBuf::from)
    };
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                assert_eq!(resolve(false, Some(&good)).unwrap(), chosen);
                assert_eq!(resolve(false, Some(&old)).unwrap(), chosen);
            });
        }
    });
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(resolve(true, None).unwrap(), chosen);
    assert_eq!(resolve(true, Some(&old)).unwrap(), chosen);
    assert_eq!(resolve(false, Some(&old)).unwrap(), chosen);
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    fs::remove_file(&chosen).unwrap();
    let replacement = resolve(true, Some(&old));
    let next = resolve(false, Some(&good));
    fs::remove_dir_all(root).unwrap();
    assert_eq!(replacement.unwrap(), alternate);
    assert_eq!(next.unwrap(), alternate);
}

#[test]
fn followup_explicit_check_replaces_fallback_even_if_file_still_exists() {
    let home = env::temp_dir().join(format!("syntra-fallback-{}", std::process::id()));
    let old = home.join("old");
    let new = home.join("new");
    let previous = fake_cli(&old);
    let current = fake_cli(&new);
    let cache = SearchPaths::default();
    cache.get(false, || None);
    cache.path.lock().unwrap().as_mut().unwrap().value = old.to_str().unwrap().into();
    let resolve = |refresh, path: Option<&Path>| prepare_with(&mut claude(&home), &cache, refresh, || path.map(|p| p.to_str().unwrap().into()), &places(&home)).map(PathBuf::from);
    assert_eq!(resolve(false, None).unwrap(), previous);
    assert_eq!(resolve(true, None).unwrap(), previous);
    cache.get(true, || Some(new.to_str().unwrap().into()));
    assert_eq!(resolve(false, Some(&new)).unwrap(), previous);
    let checked = resolve(true, Some(&new));
    let next = resolve(false, None);
    fs::remove_dir_all(home).unwrap();
    assert_eq!(checked.unwrap(), current);
    assert_eq!(next.unwrap(), current);
}

#[test]
fn followup_home_node_modules_works_for_checks_and_projects_outside_git() {
    let home = env::temp_dir().join(format!("syntra-user-bin-{}", std::process::id()));
    let project = home.join("work/app");
    let local = project.join("node_modules/.bin");
    let user = home.join("node_modules/.bin");
    fake_cli(&local);
    let expected = fake_cli(&user);
    let cache = SearchPaths::default();
    let resolve = |cwd: &Path, refresh, dirs: &[&Path]| {
        let path = env::join_paths(dirs).unwrap().into_string().unwrap();
        prepare_with(&mut claude(cwd), &cache, refresh, || Some(path.clone()), &places(&home)).map(PathBuf::from)
    };
    let check = resolve(&home, true, &[&user]);
    let chat = resolve(&project, false, &[&user]);
    let nested = prepare_with(&mut claude(&project), &SearchPaths::default(), false, || Some(env::join_paths([&local, &user]).unwrap().into_string().unwrap()), &places(&home)).map(PathBuf::from);
    fs::remove_dir_all(home).unwrap();
    assert_eq!(check.unwrap(), expected);
    assert_eq!(chat.unwrap(), expected);
    assert_eq!(nested.unwrap(), expected);
}
