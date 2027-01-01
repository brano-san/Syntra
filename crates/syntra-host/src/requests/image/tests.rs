#![allow(clippy::unwrap_used)]
use super::*;

fn directory() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("syntra-images-{}", syntra_core::ids::NativeId::unique().as_str()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn image_authority_is_limited_to_the_exact_project_file_or_live_temporary_file() {
    let dir = directory();
    let project = dir.join("work");
    fs::create_dir(&project).unwrap();
    let file = dir.join("one.png");
    let other = dir.join("two.png");
    fs::write(&file, b"outside").unwrap();
    fs::write(&other, b"another").unwrap();
    fs::write(project.join("inside.png"), b"inside").unwrap();
    let project = project.to_str().unwrap();
    let live = Some((ProviderKind::Codex, None));
    let path = file.to_str().unwrap();
    assert!(matches!(read(project, "inside.png", None, None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"inside"));
    assert!(matches!(read(project, path, live.clone(), None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"outside"));
    assert!(matches!(read(path, path, None, None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"outside"));
    assert!(read(path, other.to_str().unwrap(), None, None, i64::MAX, 0, None).is_err());
    assert!(read(project, path, None, None, i64::MAX, 0, None).is_err());
    assert!(read(project, path, live.clone(), None, 1, 0, None).is_err());
    for name in ["../one.png", "hidden/../../one.png", "asset.png:ads", ".ssh/key.png", ".env.png", "credential.png", "auth.json", "https://example.org/a.png", "//server/image.png"] {
        assert!(authorized(project, name, live.clone(), None).is_err(), "{name}");
    }
    fs::hard_link(&file, dir.join("linked.png")).unwrap();
    assert!(read(project, path, live.clone(), None, i64::MAX, 0, None).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&other, dir.join("work/alias.png")).unwrap();
        assert!(read(project, "alias.png", live, None, i64::MAX, 0, None).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn protected_names_are_checked_only_after_the_selected_project_root() {
    let dir = directory();
    for root in [".claude/worktrees/feature", "credential-helper"] {
        let root = dir.join(root);
        for folder in [".ssh", ".claude"] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("key.png"), b"key").unwrap();
        }
        fs::write(root.join("credential.png"), b"secret").unwrap();
        fs::write(root.join("pic.png"), b"picture").unwrap();
        let root_text = root.to_str().unwrap();
        for live in [None, Some((ProviderKind::Claude, None))] {
            for name in ["pic.png".into(), root.join("pic.png").to_str().unwrap().to_owned()] {
                assert!(matches!(read(root_text, &name, live.clone(), None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"picture"), "{name}");
            }
            for name in [".ssh/key.png", ".claude/key.png", "credential.png", "../pic.png"] {
                assert!(read(root_text, name, live.clone(), None, i64::MAX, 0, None).is_err(), "{name}");
            }
        }
        let attached = root.join("credential.png");
        let attached = attached.to_str().unwrap();
        assert!(read(attached, attached, None, None, i64::MAX, 0, None).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_provider_profile_is_never_a_project_root() {
    let home = PathBuf::from(resolve::facts().home);
    for folder in [".claude", ".codex", ".zcode", ".gemini", ".syntra/profiles", ".syntra/profiles/claude-0000000000000001"] {
        for root in [home.join(folder), home.join(folder).join("projects/syntra-test")] {
            assert!(authorized(root.to_str().unwrap(), "picture.png", None, None).is_err(), "{root:?}");
            let file = root.join("picture.png");
            let path = file.to_str().unwrap();
            assert!(authorized(path, path, None, None).is_err(), "{root:?}");
        }
    }
    assert!(authorized(home.join("syntra-test/.claude/worktrees/x").to_str().unwrap(), "picture.png", None, None).is_ok());
}

#[cfg(windows)]
#[test]
fn folder_case_does_not_hide_a_project_image_on_windows() {
    let dir = directory();
    let project = dir.join("Work");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("one.png"), b"one").unwrap();
    let root = project.to_str().unwrap();
    let path = root.to_uppercase().replace('\\', "/") + "/one.png";
    assert!(matches!(read(root, &path, None, None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"one"));
    assert!(read(root, &(root.to_uppercase() + "2\\one.png"), None, None, i64::MAX, 0, None).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn image_reads_never_mix_two_versions_or_follow_replaced_files() {
    let dir = directory();
    let path = dir.join("versions.png");
    fs::write(&path, vec![1; 600_000]).unwrap();
    let root = dir.to_str().unwrap();
    let reader = File::open(&path).unwrap();
    let initial = read(root, "versions.png", None, None, i64::MAX, 0, None).unwrap();
    drop(reader);
    let Reply::ImageBytes { bytes, stamp } = initial else { unreachable!() };
    assert_eq!(bytes.0.len(), 512 << 10);
    fs::rename(&path, dir.join("first.png")).unwrap();
    fs::write(&path, vec![2; 600_000]).unwrap();
    assert!(read(root, "versions.png", None, None, i64::MAX, 512 << 10, Some(stamp)).is_err());
    File::create(&path).unwrap().set_len((64 << 20) + 1).unwrap();
    assert!(matches!(read(root, "versions.png", None, None, i64::MAX, 0, None), Err(HostError { kind: HostErrorKind::TooLarge, .. })));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_vector_is_limited_to_the_exact_explicit_file() {
    let dir = directory();
    let xml = dir.join("icon.xml");
    fs::write(&xml, "<vector/>").unwrap();
    let path = xml.to_str().unwrap();
    assert!(read(path, path, None, None, i64::MAX, 0, None).is_ok());
    assert!(read(dir.to_str().unwrap(), path, None, None, i64::MAX, 0, None).is_err());
    assert!(read(path, path, Some((ProviderKind::Codex, None)), None, i64::MAX, 0, None).is_err());
    File::create(&xml).unwrap().set_len((512 << 10) + 1).unwrap();
    assert!(read(path, path, None, None, i64::MAX, 0, None).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn separate_profile_images_are_readable_only_by_that_profile_and_chat() {
    let home = resolve::facts().home;
    let project = std::env::temp_dir().join("project");
    let project = project.to_str().unwrap();
    for (provider, name, folder) in [(ProviderKind::Codex, "codex", "generated_images"), (ProviderKind::Claude, "claude", "image-cache")] {
        let profile = Path::new(&home).join(format!(".syntra/profiles/{name}-{:016x}", 42));
        let image = profile.join(folder).join("chat-1/result.png");
        let allowed = |session: &str, login, path: &Path| authorized(project, path.to_str().unwrap(), Some((provider, Some(session.into()))), login).is_ok();
        assert!(allowed("chat-1", Some(42), &image));
        assert!(!allowed("chat-1", Some(43), &image));
        assert!(!allowed("chat-1", None, &image));
        assert!(!allowed("chat-2", Some(42), &image));
        assert!(!allowed("chat-1", Some(42), &profile.join("result.png")));
        assert!(!allowed("chat-1", Some(42), &profile.join(folder).join("chat-1/credential.png")));
    }
}
