use super::*;

#[test]
fn desktop_entry_and_window_share_the_application_icon() -> Result<(), LinuxError> {
    let icon = window_icon()?;
    assert_eq!((icon.width(), icon.height()), (128, 128));
    assert!(icon.buffer().as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0));
    let launcher = include_str!("../../../../assets/syntra.desktop");
    for key in ["Icon", "StartupWMClass"] {
        assert!(launcher.lines().any(|line| line == format!("{key}={APP_ID}")));
    }
    Ok(())
}
