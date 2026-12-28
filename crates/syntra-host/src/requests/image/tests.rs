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
    assert!(matches!(read(project, "inside.png", None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"inside"));
    assert!(matches!(read(project, path, live.clone(), i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"outside"));
    assert!(matches!(read(path, path, None, i64::MAX, 0, None), Ok(Reply::ImageBytes { bytes, .. }) if bytes.0 == b"outside"));
    assert!(read(path, other.to_str().unwrap(), None, i64::MAX, 0, None).is_err());
    assert!(read(project, path, None, i64::MAX, 0, None).is_err());
    assert!(read(project, path, live.clone(), 1, 0, None).is_err());
    for name in ["../one.png", "hidden/../../one.png", "asset.png:ads", ".ssh/key.png", ".env.png", "credential.png", "auth.json", "https://example.org/a.png", "//server/image.png"] {
        assert!(authorized(project, name, live.clone()).is_err(), "{name}");
    }
    fs::hard_link(&file, dir.join("linked.png")).unwrap();
    assert!(read(project, path, live.clone(), i64::MAX, 0, None).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&other, dir.join("work/alias.png")).unwrap();
        assert!(read(project, "alias.png", live, i64::MAX, 0, None).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn image_reads_never_mix_two_versions_or_follow_replaced_files() {
    let dir = directory();
    let path = dir.join("versions.png");
    fs::write(&path, vec![1; 600_000]).unwrap();
    let root = dir.to_str().unwrap();
    let reader = File::open(&path).unwrap();
    let initial = read(root, "versions.png", None, i64::MAX, 0, None).unwrap();
    drop(reader);
    let Reply::ImageBytes { bytes, stamp } = initial else { unreachable!() };
    assert_eq!(bytes.0.len(), 512 << 10);
    fs::rename(&path, dir.join("first.png")).unwrap();
    fs::write(&path, vec![2; 600_000]).unwrap();
    assert!(read(root, "versions.png", None, i64::MAX, 512 << 10, Some(stamp)).is_err());
    File::create(&path).unwrap().set_len((64 << 20) + 1).unwrap();
    assert!(matches!(read(root, "versions.png", None, i64::MAX, 0, None), Err(HostError { kind: HostErrorKind::TooLarge, .. })));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_vector_is_limited_to_the_exact_explicit_file() {
    let dir = directory();
    let xml = dir.join("icon.xml");
    fs::write(&xml, "<vector/>").unwrap();
    let path = xml.to_str().unwrap();
    assert!(read(path, path, None, i64::MAX, 0, None).is_ok());
    assert!(read(dir.to_str().unwrap(), path, None, i64::MAX, 0, None).is_err());
    assert!(read(path, path, Some((ProviderKind::Codex, None)), i64::MAX, 0, None).is_err());
    File::create(&xml).unwrap().set_len((512 << 10) + 1).unwrap();
    assert!(read(path, path, None, i64::MAX, 0, None).is_err());
    fs::remove_dir_all(dir).unwrap();
}
