#![allow(clippy::unwrap_used)]
use super::*;
#[test]
fn command_paths_and_input_are_bounded() {
    for name in ["..", "../auth", "..\\x", "/root", "c:bad", "a/b", "--help", "file."] {
        assert!(!safe_name(name))
    }
    assert!(safe_name("проект-v2.1"));
    for action in ["update", "start", "restart"] {
        let error = execute("", Utility::Daemon(action.into()), &AtomicBool::new(false)).unwrap_err();
        assert_eq!(error.message, "invalid daemon command");
    }
    assert!(execute("", Utility::Cloud { environment: "--help".into(), prompt: "a".into() }, &AtomicBool::new(false)).is_err());
}
#[test]
fn cloud_answers_exclude_internal_events() {
    let stream = "{\"type\":\"item.completed\",\"item\":{\"type\":\"reasoning\",\"text\":\"internal\"}}\n{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Ответ\"}}\n";
    assert!(cloud_answer(stream).is_err());
    assert_eq!(cloud_answer(&format!("{stream}{{\"type\":\"turn.completed\"}}")).unwrap(), "Ответ");
    assert!(cloud_answer(&format!("{stream}{{\"type\":\"turn.failed\"}}")).is_err());
}
#[test]
fn feedback_saves_the_supplied_description() {
    let dir = std::env::temp_dir().join(format!("syntra-utility-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&dir).unwrap();
    let saved = save(&dir, ProviderKind::Claude, "Report body").unwrap();
    assert!(fs::read_to_string(saved).unwrap().contains("Report body"));
    fs::remove_dir_all(dir).unwrap();
}
