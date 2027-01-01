use super::*;

#[test]
fn preview_distinguishes_empty_binary_and_interrupted_reads() {
    assert!(matches!(file_preview(&[], false), FilePreview::Empty));
    assert!(matches!(file_preview(&[], true), FilePreview::Failed(_)));
    assert!(matches!(file_preview(b"start\0end", false), FilePreview::Binary));
    assert!(matches!(file_preview("ок\nнет".as_bytes(), true), FilePreview::Text { text, truncated: true } if &*text=="ок\n"));
}

#[test]
fn io_errors_keep_context_and_do_not_display_raw_diagnostics() {
    use std::io::ErrorKind;
    let action = phrase!("Could not save a copy.", "Не удалось сохранить копию.");
    for (kind, en, ru) in [
        (ErrorKind::NotFound, "not found", "не найдены"),
        (ErrorKind::PermissionDenied, "Access denied", "Нет доступа"),
        (ErrorKind::StorageFull, "free space", "Недостаточно места"),
        (ErrorKind::AlreadyExists, "different name", "другое имя"),
        (ErrorKind::InvalidFilename, "shorter name", "короткое имя"),
    ] {
        let diagnostic = std::io::Error::new(kind, "secret=test-only-private-data");
        let text = Error::from(diagnostic).context(action).to_string();
        assert!(!text.contains("secret"));
        for (russian, expected) in [(true, ru), (false, en)] {
            let message = syntra_core::phrase::pick(&text, russian);
            assert!(message.starts_with(syntra_core::phrase::pick(action, russian).as_ref()));
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains(['\u{1e}', '\u{1f}']));
        }
    }
    assert!(matches!(Error::Cancelled.context(action), Error::Cancelled));
}

#[test]
fn links_keep_spaces_and_reject_network_devices_and_alternate_streams() {
    let wsl = Target::wsl("guid", "Ubuntu", "user");
    for path in [r"\\server\share\a.txt", "//server/share", r"\\?\C:\a", r"\/server/share", r"c:\file.txt:ads", "file:///tmp/x", "a\0b"] {
        assert!(!valid_path(&Target::Local, path));
        assert!(!valid_path(&wsl, path));
    }
    assert!(valid_path(&wsl, "../file with spaces.md"));
    let (path, column) = suffix("docs/a file.rs:7:2");
    assert_eq!(column, Some(2));
    assert_eq!(suffix(path), ("docs/a file.rs", Some(7)));
    assert!(url("https://example.org/a%20b"));
    assert!(!url("file:///C:/something.exe"));
    assert!(!url("https://?bad"));
}

#[cfg(windows)]
#[test]
fn windows_device_components_are_not_documents() {
    for name in ["NUL", "folder/con.txt", "aux.dat", "COM1.png", "LPT2", "CONOUT$"] {
        assert!(!valid_path(&Target::Local, name), "{name}");
    }
}

struct Disk;
impl WorkPort for Disk {
    fn request(&self, _: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        if let Request::Read { path, offset, limit } = request {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = std::fs::File::open(path)?;
            let total = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = vec![];
            file.take(limit as u64).read_to_end(&mut bytes)?;
            return Ok(Reply::Bytes { bytes: syntra_host::proto::Payload(bytes), total });
        }
        let Request::Stat { path, base } = request else { return Err(Error::Unsupported) };
        let path = std::path::PathBuf::from(base.unwrap_or_default()).join(path).canonicalize()?;
        let meta = path.metadata()?;
        let path = path.to_str().unwrap();
        Ok(Reply::Stat(syntra_host::proto::FileStat { path: path.strip_prefix(r"\\?\").unwrap_or(path).into(), directory: meta.is_dir(), size: meta.len(), modified_ms: 0 }))
    }
    fn upload(&self, _: &TargetPath, _: &str, _: Vec<u8>, _: &Cancellation) -> Result<TargetPath> {
        Err(Error::Unsupported)
    }
    fn read(&self, _: Effect, _: &Cancellation) -> Result<Update> {
        Err(Error::Unsupported)
    }
    fn page(&self, _: SessionId, _: &Scope, _: std::ops::Range<u32>, _: &Cancellation) -> Result<Vec<Arc<syntra_core::transcript::Block>>> {
        Err(Error::Unsupported)
    }
    fn copy_text(&self) -> CopyText {
        |_, _, _, _, _, _, _| {}
    }
    fn resource(&self, _: TargetPath, _: OpenAction, _: Option<u32>, _: Option<syntra_ui::effect::DecodedImage>, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn open_url(&self, _: &str, _: &Cancellation) -> Result<()> {
        Err(Error::Unsupported)
    }
}

#[test]
fn antigravity_rechecks_type_environment_and_size_before_every_send() {
    let path = std::env::temp_dir().join(NativeId::unique().as_str()).with_extension("pdf");
    let source = TargetPath { target: Target::Local, path: path.to_str().unwrap().into() };
    let attachment = Attachment { source: source.clone(), media_type: "application/pdf".into(), image: false };
    let cancel = Cancellation::default();
    let load = |target: &Target, file| antigravity::read_media(&Disk, &cancel, target, vec![file], Oversized::Reject);
    std::fs::write(&path, b"%PDF-1.6").unwrap();
    assert_eq!(load(&Target::Local, attachment.clone()).unwrap(), [(source, b"%PDF-1.6".to_vec())]);
    assert!(matches!(load(&Target::wsl("r", "d", "u"), attachment.clone()), Err(Error::TargetMismatch)));
    let mut relative = attachment.clone();
    relative.source.path = "../file.pdf".into();
    assert!(matches!(load(&Target::Local, relative), Err(Error::TargetMismatch)));
    std::fs::write(&path, b"not a PDF").unwrap();
    assert!(matches!(load(&Target::Local, attachment.clone()), Err(Error::InvalidData)));
    let link = |image| antigravity::read_media(&Disk, &cancel, &Target::Local, vec![Attachment { image, ..attachment.clone() }], Oversized::Link);
    assert!(link(false).unwrap().is_empty());
    std::fs::File::create(&path).unwrap().set_len((6 << 20) + 1).unwrap();
    assert!(link(false).unwrap().is_empty());
    assert!(matches!(link(true), Err(Error::TooLarge)));
    std::fs::File::create(&path).unwrap().set_len((20 << 20) + 1).unwrap();
    assert!(matches!(load(&Target::Local, attachment.clone()), Err(Error::TooLarge)));
    cancel.cancel();
    assert!(load(&Target::Local, attachment).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn confirmed_project_images_keep_their_path_below_the_real_root() {
    let dir = std::env::temp_dir().join(NativeId::unique().as_str());
    let real = dir.join("Work");
    let link = dir.join("Linked");
    std::fs::create_dir_all(real.join("Art")).unwrap();
    std::fs::write(real.join("Art/one.png"), b"one").unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&link, &real]).output().unwrap().status.success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let resolved = stat(&Disk, &Target::Local, real.to_str().unwrap().into(), None, &Cancellation::default()).unwrap().path;
    let file = |base: &Path, path: &Path| image_file(&Disk, &Target::Local, base.to_str().unwrap(), path.to_str().unwrap(), 64, &Cancellation::default()).map(|(root, name, _)| (root.path.to_string(), name.replace('\\', "/")));
    for (base, path) in [(&link, link.join("Art/one.png")), (&link, real.join("Art/one.png")), (&real, link.join("Art/one.png")), (&link, "Art/one.png".into())] {
        let (root, name) = file(base, &path).unwrap();
        assert!(root == resolved || root == real.to_str().unwrap(), "{root}");
        assert_eq!(name, "Art/one.png");
    }
    let inner = real.join("Inner");
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&inner, &real.join("Art")]).output().unwrap().status.success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(real.join("Art"), &inner).unwrap();
    for (base, path) in [(&real, dir.join("./Work/Inner/one.png")), (&real, link.join("Inner/one.png")), (&link, dir.join("./Work/./Inner/one.png")), (&link, link.join("./Inner/one.png"))] {
        assert_eq!(file(base, &path).unwrap().1, "Inner/one.png", "{path:?}");
    }
    #[cfg(windows)]
    std::fs::remove_dir(&inner).unwrap();
    let attached = link.join("Art/one.png");
    let (root, name) = file(&attached, &attached).unwrap();
    assert_eq!(root.replace('\\', "/"), name);
    assert_eq!(Path::new(&root), Path::new(&resolved).join("Art/one.png"));
    #[cfg(windows)]
    {
        let upper = real.to_str().unwrap().to_uppercase().replace('\\', "/");
        assert_eq!(file(&real, Path::new(&format!("{upper}/Art/one.png"))).unwrap().1, "Art/one.png");
        assert_eq!(file(Path::new(&upper), &real.join("Art/one.png")).unwrap().1, "Art/one.png");
        std::fs::remove_dir(&link).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn feedback08_image_paths_follow_origin_and_reject_cross_environment_lookups() {
    let target = Target::wsl("guid", "Ubuntu", "user");
    assert_eq!(image_path(&target, "file:///project/%D0%AF%20a.png").unwrap(), "/project/Я a.png");
    assert_eq!(image_path(&target, r"\\wsl.localhost\Ubuntu\project\win.png").unwrap(), "/project/win.png");
    for source in [r"\\wsl.localhost\Debian\project\win.png", "file://remote/path.png", "sandbox:/mnt/data/expired.png", ""] {
        assert!(image_path(&target, source).is_err());
    }
    #[cfg(windows)]
    for source in ["/E:/JEMU/main window.png", "file:///E:/JEMU/main%20window.png"] {
        assert_eq!(image_path(&Target::Local, source).unwrap(), "E:/JEMU/main window.png");
    }
}
