#![allow(clippy::unwrap_used)]
use super::*;

const NEWER: &[u8] = include_bytes!("fixtures/newer.db");

struct Profile(PathBuf);

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_profile_from_a_newer_version_names_the_release_page_and_the_compatible_copy() {
    let profile = Profile(std::env::temp_dir().join(format!("syntra-boot-{}-{}", std::process::id(), SessionId::fresh().0)));
    std::fs::create_dir(&profile.0).unwrap();
    let database = profile.0.join("syntra.db");
    std::fs::write(&database, NEWER).unwrap();
    let told = |russian| match open_store(&database) {
        Err(error) => phrase::pick(&error.to_string(), russian).into_owned(),
        Ok(_) => panic!("opened a profile from a newer version"),
    };
    std::fs::copy(&database, profile.0.join("syntra.db.backup.0")).unwrap();
    for russian in [false, true] {
        let text = told(russian);
        assert!(text.contains("99") && text.contains(RELEASES) && !text.contains("backup"), "{text}");
    }
    let mut compatible = NEWER.to_vec();
    *compatible.last_mut().unwrap() = u8::try_from(syntra_store::SCHEMA_VERSION).unwrap();
    std::fs::write(profile.0.join("syntra.db.backup.3"), compatible).unwrap();
    let folder = profile.0.to_string_lossy();
    for russian in [false, true] {
        let text = told(russian);
        for part in ["syntra.db.backup.3", "syntra.db-wal", "syntra.db-shm", RELEASES, &*folder] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    assert_eq!(std::fs::read(&database).unwrap(), NEWER);
}

#[test]
fn catalog_reports_record_recovery_once() {
    let mut snapshot = syntra_store::Snapshot::default();
    assert!(catalog_notice(&snapshot).is_none());
    snapshot.unreadable_entries = 5;
    let message = catalog_notice(&snapshot).unwrap();
    assert!(syntra_core::phrase::pick(&message, false).contains("5."));
    assert!(syntra_core::phrase::pick(&message, true).contains("5."));
    for russian in [false, true] {
        assert!(syntra_core::phrase::pick(&message, russian).contains("syntra.db.catalog.N"));
    }
    snapshot.unreadable_sessions = vec![SessionId(1), SessionId(2)];
    let message = catalog_notice(&snapshot).unwrap();
    assert!(syntra_core::phrase::pick(&message, false).contains("2."));
    assert!(syntra_core::phrase::pick(&message, true).contains("2."));
    snapshot.recovered_settings = true;
    let message = catalog_notice(&snapshot).unwrap();
    assert!(message.contains("syntra.db.settings.N"));
}

#[cfg(unix)]
#[test]
fn existing_default_profile_tolerates_denied_chmod_and_restricts_owned_folders() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("syntra-mode-{}", SessionId::fresh().0));
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut attempted = false;
    restrict_profile(&folder, |_, mode| {
        attempted = true;
        assert_eq!(mode.mode(), 0o700);
        Err(std::io::ErrorKind::PermissionDenied.into())
    })
    .unwrap();
    assert!(attempted);
    assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    restrict_profile(&folder, |path, mode| std::fs::set_permissions(path, mode)).unwrap();
    assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::remove_dir(&folder).unwrap();
}

#[cfg(unix)]
#[test]
fn new_profile_is_private_and_an_existing_custom_folder_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("syntra-private-{}", SessionId::fresh().0));
    prepare_data_folder(&folder).unwrap();
    assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o750)).unwrap();
    prepare_data_folder(&folder).unwrap();
    assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o750);
    let store = Store::open(folder.join("syntra.db")).unwrap();
    for suffix in ["", "-wal", "-shm", ".lock"] {
        let file = folder.join(format!("syntra.db{suffix}"));
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    drop(store);
    std::fs::remove_dir_all(&folder).unwrap();
}
