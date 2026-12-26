use super::*;

#[test]
fn each_language_reads_its_own_words_around_foreign_text() {
    let text = format!("{} (1): {}", phrase!("Exited", "Завершился"), phrase!("sign in", "войдите"));
    assert_eq!(pick(&text, false), "Exited (1): sign in");
    assert_eq!(pick(&text, true), "Завершился (1): войдите");
    assert!(matches!(pick("a / b", true), Cow::Borrowed("a / b")));
}
