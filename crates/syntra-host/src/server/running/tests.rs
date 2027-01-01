#![allow(clippy::unwrap_used)]
use super::*;

#[cfg(windows)]
#[test]
fn only_a_started_process_without_a_reported_exit_stays_unsettled() {
    let program = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    for (program, settled) in [(program, false), ("Z:/syntra-missing/agent.exe".into(), true)] {
        let (control, reports) = bounded(1);
        drop(reports);
        let (bulk, _low) = bounded(0);
        let (_cancel, abort) = bounded(0);
        let out = Outbox { version: crate::proto::NEWEST_VERSION, usage: Default::default(), qwen: Default::default(), control, bulk, abort };
        let (done, completed) = bounded(1);
        let launch = Launch { program: Program::Path(program), args: vec!["--list".into()], cwd: std::env::temp_dir().to_string_lossy().into_owned(), env: Vec::new() };
        let _running = Running::start(ProcessId(1), launch, false, out, done).unwrap();
        assert_eq!(completed.recv_timeout(Duration::from_secs(10)).unwrap(), (ProcessId(1), settled));
    }
}

#[test]
fn claude_autocompact_skips_overrides_if_inherited_policy_is_unknown_or_active() {
    let response = |source: &str| serde_json::json!({"type":"control_response","response":{"request_id":"window","subtype":"success","response":{"autocompactSource":source}}}).to_string();
    assert!(provider_default(response("model-default").as_bytes()));
    for source in ["settings", "environment", "managed", "unknown", ""] {
        assert!(!provider_default(response(source).as_bytes()));
    }
    assert!(!provider_default(b"{}\ninvalid"));
}
