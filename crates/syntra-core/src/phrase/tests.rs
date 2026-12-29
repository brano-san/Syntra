use super::*;

#[test]
fn each_language_reads_its_own_words_around_foreign_text() {
    let text = format!("{} (1): {}", phrase!("Exited", "Завершился"), phrase!("sign in", "войдите"));
    assert_eq!(pick(&text, false), "Exited (1): sign in");
    assert_eq!(pick(&text, true), "Завершился (1): войдите");
    assert!(matches!(pick("a / b", true), Cow::Borrowed("a / b")));
    assert_eq!(pick(phrase!("Fallback", ""), true), "Fallback");
}

#[test]
fn budget_never_splits_a_bilingual_placeholder() {
    let field = crate::phrase!("[Hidden]", "[Скрыто]");
    let text = format!("safe {field} end");
    for limit in 5..5 + field.len() {
        assert_eq!(super::prefix(&text, limit), "safe ");
    }
    for (russian, expected) in [(false, "safe [Hidden]"), (true, "safe [Скрыто]")] {
        assert_eq!(super::pick(super::prefix(&text, 5 + field.len()), russian), expected);
    }
}
