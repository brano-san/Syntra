use super::*;

#[test]
fn review_marker_identifies_the_absolute_database_without_case_folding() -> std::io::Result<()> {
    let relative = Path::new("one/syntra.db");
    let absolute = std::path::absolute(relative)?;
    assert_eq!(marker(relative), marker(&absolute));
    assert_ne!(marker(relative), marker(Path::new("ONE/syntra.db")));
    Ok(())
}
