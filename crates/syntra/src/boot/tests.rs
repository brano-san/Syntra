#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn catalog_reports_record_recovery_once() {
    let mut snapshot = syntra_store::Snapshot::default();
    assert!(catalog_notice(&snapshot).is_none());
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
