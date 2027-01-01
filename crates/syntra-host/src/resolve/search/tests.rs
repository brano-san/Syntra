#![allow(clippy::unwrap_used)]
use super::*;
use super::discovery::places;
#[cfg(windows)]
use super::discovery::program;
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
    fs::write(&file, program(3)).unwrap();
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

fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([link, target].map(|path| path.components().collect::<PathBuf>())).output().unwrap().status.success());
}

#[test]
fn a_personal_bin_linked_elsewhere_is_judged_by_its_real_folder() {
    let home = env::temp_dir().join(format!("syntra-linked-bin-{}", std::process::id()));
    let project = home.join("work/app");
    let local = project.join("node_modules/.bin");
    let tools = home.join("tools");
    let link = home.join("node_modules/.bin");
    fake_cli(&local);
    fake_cli(&tools);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let resolve = |cwd: &Path| prepare_with(&mut claude(cwd), &SearchPaths::default(), false, || Some(link.to_str().unwrap().into()), &places(&home)).map(PathBuf::from);
    link_folder(&local, &link);
    let linked = [&project, &home, &tools].map(|cwd| resolve(cwd));
    #[cfg(unix)]
    fs::remove_file(&link).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
    link_folder(&tools, &link);
    let moved = resolve(&project);
    fs::remove_dir_all(&home).unwrap();
    for result in linked {
        assert_eq!(result.unwrap_err().kind, HostErrorKind::NotFound);
    }
    assert!(moved.is_ok(), "{moved:?}");
}

#[cfg(unix)]
#[test]
fn npm_links_in_the_personal_bin_still_start_their_package() {
    let home = env::temp_dir().join(format!("syntra-npm-links-{}", std::process::id()));
    let project = home.join("work/app");
    let bin = home.join("node_modules/.bin");
    let package = fake_cli(&home.join("node_modules/tool"));
    let foreign = fake_cli(&project.join("tool"));
    fs::create_dir_all(&bin).unwrap();
    let resolve = |cwd: &Path| prepare_with(&mut claude(cwd), &SearchPaths::default(), false, || Some(bin.to_str().unwrap().into()), &places(&home)).map(PathBuf::from);
    std::os::unix::fs::symlink(&package, bin.join("claude")).unwrap();
    let started = [&project, &home].map(|cwd| resolve(cwd));
    fs::remove_file(bin.join("claude")).unwrap();
    std::os::unix::fs::symlink(&foreign, bin.join("claude")).unwrap();
    let rejected = resolve(&project);
    fs::remove_dir_all(&home).unwrap();
    for result in started {
        assert_eq!(result.unwrap(), package);
    }
    assert!(rejected.is_err());
}

#[cfg(windows)]
#[test]
fn a_remembered_launcher_that_became_a_desktop_app_is_not_started() {
    static PROBES: AtomicUsize = AtomicUsize::new(0);
    let home = env::temp_dir().join(format!("syntra-became-desktop-{}", std::process::id()));
    let [bin, old, desktop] = ["bin", "old", "Programs/Claude"].map(|folder| home.join(folder));
    let file = fake_cli(&old);
    link_folder(&old, &bin);
    let mut places = places(&home);
    places.usable = |_| {
        PROBES.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    places.local = Some(home.clone());
    let cache = SearchPaths::default();
    let resolve = |refresh| prepare_with(&mut claude(&home), &cache, refresh, || Some(bin.to_str().unwrap().into()), &places).map(PathBuf::from);
    let first = resolve(false);
    let remembered = resolve(false);
    let probes = PROBES.load(Ordering::SeqCst);
    fs::write(&file, program(2)).unwrap();
    let windowed = resolve(false);
    let checked = resolve(true);
    fs::write(&file, program(3)).unwrap();
    let restored = resolve(false);
    fake_cli(&desktop);
    fs::remove_dir(&bin).unwrap();
    link_folder(&desktop, &bin);
    let application = resolve(false);
    let total = PROBES.load(Ordering::SeqCst);
    fs::remove_dir_all(&home).unwrap();
    assert_eq!([first.unwrap(), remembered.unwrap(), restored.unwrap()], [(); 3].map(|_| bin.join("claude.exe")));
    assert_eq!(windowed.unwrap_err().kind, HostErrorKind::Unsupported);
    assert_eq!(checked.unwrap_err().kind, HostErrorKind::Unsupported);
    assert_eq!(application.unwrap_err().message, "claude desktop only");
    assert_eq!((probes, total), (1, 1));
}

#[test]
fn an_old_python_kimi_is_skipped_for_a_valid_install_and_named_when_alone() {
    let home = env::temp_dir().join(format!("syntra-kimi-legacy-{}", std::process::id()));
    let old = home.join("old");
    let current = home.join(".kimi-code/bin");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&current).unwrap();
    let name = format!("kimi{}", env::consts::EXE_SUFFIX);
    #[cfg(windows)]
    fs::write(old.join(&name), [program(3), b"from kimi_cli.__main__ import main".to_vec()].concat()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(old.join(&name), "#!/bin/sh\nfrom kimi_cli.__main__ import main\n").unwrap();
        fs::set_permissions(old.join(&name), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let prepare = |explicit: Option<PathBuf>, cwd: &Path| {
        let mut launch = Launch { program: Program::Named("kimi".into()), args: vec!["acp".into()], cwd: cwd.to_str().unwrap().into(), env: vec![] };
        if let Some(path) = explicit {
            launch.env.push(("SYNTRA_KIMI_PATH".into(), Some(path.to_str().unwrap().into())));
        }
        prepare_with(&mut launch, &SearchPaths::default(), true, || Some(old.to_str().unwrap().into()), &places(&home)).map(|exe| (PathBuf::from(exe), launch.env))
    };
    let alone = prepare(None, &home);
    let chosen = prepare(Some(old.join(&name)), &home);
    fs::copy(fake_cli(&home.join("fake")), current.join(&name)).unwrap();
    let found = prepare(None, &home);
    let missing = prepare(Some(home.join("absent")), &home);
    fs::remove_dir_all(&home).unwrap();
    for error in [alone.unwrap_err(), chosen.unwrap_err()] {
        assert_eq!((error.kind, error.message.as_str()), (HostErrorKind::Unsupported, "kimi legacy"));
    }
    let (exe, launch_env) = found.unwrap();
    assert_eq!(exe, current.join(&name));
    assert!(launch_env.contains(&("KIMI_CODE_NO_AUTO_UPDATE".into(), Some("1".into()))));
    assert_eq!(missing.unwrap_err().message, "invalid provider override");
}

#[test]
fn zcode_script_requires_trusted_node_and_bundle_resources() {
    let home = env::temp_dir().join(format!("syntra-zcode-bundle-{}", std::process::id()));
    let project = home.join("project");
    let bin = home.join("bin");
    let script = home.join("Programs/ZCode/resources/glm/zcode.cjs");
    let config = home.join("Programs/ZCode/resources/config/provider/zcode-builtin.json");
    for folder in [&bin, &project, script.parent().unwrap(), config.parent().unwrap()] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(&script, []).unwrap();
    let node = bin.join(format!("node{}", env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    fs::copy("/bin/echo", &node).unwrap();
    #[cfg(windows)]
    fs::write(&node, program(3)).unwrap();
    let mut places = places(&home);
    places.usable = |probe| if probe.provider == Some(syntra_core::event::ProviderKind::ZCode) && probe.script.is_some_and(|s| s.ends_with("resources/glm/zcode.cjs")) { Ok(()) } else { Err("zcode incompatible") };
    let prepare = |file: &Path| {
        let mut launch = Launch { program: Program::Named("zcode".into()), args: vec!["app-server".into(), "--stdio".into()], cwd: project.to_string_lossy().into(), env: vec![("SYNTRA_ZCODE_PATH".into(), Some(file.to_string_lossy().into_owned()))] };
        let executable = prepare_with(&mut launch, &SearchPaths::default(), true, || Some(bin.to_string_lossy().into_owned()), &places)?;
        Ok::<_, HostError>((executable, launch))
    };
    assert!(prepare(&script).is_err());
    fs::write(&config, b"{}").unwrap();
    let (executable, launch) = prepare(&script).unwrap();
    assert_eq!(Path::new(&executable).canonicalize().unwrap(), node.canonicalize().unwrap());
    assert_eq!(Path::new(launcher(&launch, &executable)), script);
    assert_eq!(&launch.args[1..], ["app-server", "--stdio"]);
    assert!(launch.env.iter().any(|(k, v)| k == "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE" && v.as_deref().map(Path::new) == Some(config.as_path())));
    fs::write(project.join("zcode.cjs"), []).unwrap();
    assert!(prepare(&project.join("zcode.cjs")).is_err());
    fs::remove_dir_all(&home).unwrap();
}

#[cfg(windows)]
#[test]
fn zcode_desktop_alone_is_never_an_agent() {
    let home = env::temp_dir().join(format!("syntra-zcode-desktop-{}", std::process::id()));
    let app = home.join("Programs/ZCode/ZCode.exe");
    fs::create_dir_all(app.parent().unwrap()).unwrap();
    fs::write(&app, program(2)).unwrap();
    let mut places = places(&home);
    places.local = Some(home.clone());
    let mut launch = Launch { program: Program::Named("zcode".into()), args: vec![], cwd: home.to_string_lossy().into(), env: vec![] };
    let result = prepare_with(&mut launch, &SearchPaths::default(), true, || Some(String::new()), &places);
    fs::remove_dir_all(&home).unwrap();
    assert_eq!(result.unwrap_err().message, "zcode desktop only");
}

#[cfg(windows)]
#[test]
fn opencode_desktop_cli_is_found_without_a_path_entry() {
    let home = env::temp_dir().join(format!("syntra-opencode-desktop-{}", std::process::id()));
    let file = home.join("Programs/ai.opencode.desktop/opencode-cli.exe");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, program(3)).unwrap();
    let mut places = places(&home);
    places.local = Some(home.clone());
    let mut launch = Launch { program: Program::Named("opencode".into()), args: vec![], cwd: home.to_string_lossy().into(), env: vec![] };
    let result = prepare_with(&mut launch, &SearchPaths::default(), true, || Some(String::new()), &places);
    fs::remove_dir_all(&home).unwrap();
    assert_eq!(Path::new(&result.unwrap()), file);
}
