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
