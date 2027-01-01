#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn provider_list_is_parsed_without_sources_and_bounded() {
    let text = "managed:kimi-code  type=kimi  models=3  source=oauth\nteam  type=openai  models=0  source=apiJson(https://private.invalid/key)\n__kimi_env__  type=kimi  models=1  source=inline\n";
    let access = parse(text, true).unwrap();
    assert!(access.subscription);
    assert_eq!(access.others, ["team"]);
    assert_eq!(parse(text, false).unwrap().others, ["team", ENVIRONMENT_PROVIDER]);
    let signed_in = parse("managed:kimi-code  type=kimi  models=3  source=oauth\n\nDefault model: kimi-code/k3\n", false).unwrap();
    assert!(signed_in.subscription && signed_in.others.is_empty());
    let inline = parse("managed:kimi-code  type=kimi  models=3  source=inline", false).unwrap();
    assert!(!inline.subscription);
    assert_eq!(inline.others, [SUBSCRIPTION]);
    assert_eq!(parse("No providers configured.\n", false), Some(ProviderAccess::default()));
    for text in ["", "error", "team  type=openai  models=x  source=inline"] {
        assert_eq!(parse(text, false), None);
    }
    let many = (0..40).map(|n| format!("{n}\u{1b}{}  type=a  models=1  source=inline\n", "я".repeat(100))).collect::<String>();
    let others = parse(&many, false).unwrap().others;
    assert_eq!(others.len(), MAX_PROVIDERS);
    assert!(others.iter().all(|name| name.chars().count() == MAX_NAME && !name.contains('\u{1b}')));
}

#[test]
fn overrides_name_only_the_variables_that_take_effect() {
    let set = |name: &str, value: Option<&str>| (name.to_owned(), value.map(str::to_owned));
    assert!(overrides(&[], |_| false).is_empty());
    assert!(overrides(&[], |name| name == MODEL).is_empty());
    assert!(overrides(&[], |name| name == "KIMI_MODEL_API_KEY").is_empty());
    assert_eq!(overrides(&[set("KIMI_MODEL_API_KEY", Some("secret"))], |name| name == MODEL), [MODEL]);
    assert_eq!(overrides(&[], |name| name != MODEL), OVERRIDES);
    assert!(overrides(&[set("KIMI_OAUTH_HOST", Some("a")), set("KIMI_OAUTH_HOST", Some(" "))], |_| false).is_empty());
    assert!(overrides(&[set("KIMI_OAUTH_HOST", None)], |name| name == "KIMI_OAUTH_HOST").is_empty());
}

#[test]
fn sign_out_requires_the_capability_and_a_successful_reply() {
    let run = |replies: &[serde_json::Value]| {
        let output = replies.iter().map(|reply| format!("{reply}\n")).collect::<String>();
        let mut input = Vec::new();
        let result = sign_out(&mut input, output.as_bytes());
        (result, String::from_utf8(input).unwrap())
    };
    let ready = |name: &str, auth: serde_json::Value| json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":name},"agentCapabilities":{"auth":auth}}});
    let initialized = ready("Kimi Code CLI", json!({"logout":{}}));
    let done = json!({"jsonrpc":"2.0","id":2,"result":{}});
    let (result, sent) = run(&[initialized.clone(), done.clone()]);
    assert_eq!(result, Ok(()));
    assert_eq!(sent.lines().count(), 2);
    for first in [ready("Other", json!({"logout":{}})), ready("Kimi Code CLI", json!({}))] {
        let (result, sent) = run(&[first, done.clone()]);
        assert_eq!(result.unwrap_err().kind, HostErrorKind::Unsupported);
        assert!(!sent.contains("\"logout\""));
    }
    let error = json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"private"}});
    for replies in [vec![initialized.clone(), error], vec![initialized]] {
        assert_eq!(run(&replies).0, Err(logout_failed()));
    }
}

#[cfg(windows)]
#[test]
fn a_silent_logout_is_stopped_at_the_limit_and_on_request() {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe").to_str().unwrap().to_owned();
    let launch = Launch { program: Program::Path(exe.clone()), args: ["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep 30"].map(str::to_owned).into(), cwd: std::env::temp_dir().to_str().unwrap().into(), env: vec![] };
    let started = Instant::now();
    assert_eq!(run_logout(&exe, &launch, Duration::from_millis(300), &AtomicBool::new(false)).unwrap_err().message, "command timed out");
    assert_eq!(run_logout(&exe, &launch, Duration::from_secs(20), &AtomicBool::new(true)).unwrap_err().kind, HostErrorKind::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
}
