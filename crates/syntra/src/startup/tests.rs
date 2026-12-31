use super::*;

#[test]
fn every_startup_error_follows_the_interface_language() {
    for error in [LinuxError::Window("os error 2".into()), LinuxError::Graphics("os error 2".into()), LinuxError::DeviceLost, LinuxError::NoFonts, LinuxError::InvalidSize] {
        let [title, body] = failure(&error, true);
        let reason = body.lines().next().unwrap_or_default();
        for text in [title.as_str(), reason] {
            assert!(text.chars().any(|letter| ('а'..='я').contains(&letter)), "{text}");
        }
        assert_eq!(body.contains("os error 2"), matches!(error, LinuxError::Window(_) | LinuxError::Graphics(_)));
        assert!(failure(&error, false).iter().all(|text| text.is_ascii()));
    }
}
