#![allow(clippy::unwrap_used)]
use super::*;

use syntra_core::event::AcpAgent;

#[test]
fn every_provider_has_a_version_source_and_non_installable_feeds_require_matching_identity() {
    for provider in ProviderKind::all_providers() {
        let minimum = provider.cli_support().minimum;
        assert!(provider.cli_below_minimum("0.0.0"), "{provider:?}");
        assert!(!provider.cli_below_minimum(minimum));
        assert!(!provider.cli_below_minimum("unknown"));
        let source = provider.cli_support().feed;
        let release = lookup(provider, Method::Other, "latest", |url| {
            assert!(url.starts_with("https://"));
            let body = match source {
                Feed::Registry(id) => {
                    assert!(url.ends_with(&format!("/{id}/agent.json")));
                    serde_json::json!({"id":id, "version":"1.2.3"})
                }
                Feed::OpenCode => {
                    assert!(url.ends_with("/anomalyco/opencode/releases/latest"));
                    serde_json::json!({"tag_name":format!("v{minimum}"),"draft":false,"prerelease":false})
                }
                Feed::Package(name, bin) => {
                    assert!(url.ends_with(&format!("{}/latest", name.replace('/', "%2f"))));
                    serde_json::json!({"name":name, "bin":{bin:"cli.js"}, "version":"1.2.3"})
                }
                Feed::ZCode if url.ends_with("/releases/latest") => serde_json::json!({"tag_name":"v4.0.0"}),
                Feed::ZCode => {
                    assert!(url.ends_with("/v4.0.0/apps/zcode-cli/package.json"));
                    serde_json::json!({"name":"zcode-cli","version":"1.2.3"})
                }
                Feed::Claude => return Some(b"1.2.3".to_vec()),
                Feed::Codex => {
                    let os = if cfg!(windows) { "win32" } else { "linux" };
                    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
                    serde_json::json!({"name":"@openai/codex","version":"1.2.3","bin":{"codex":"bin/codex.js"},"optionalDependencies":{format!("@openai/codex-{os}-{arch}"):format!("npm:@openai/codex@1.2.3-{os}-{arch}")}})
                }
                Feed::Antigravity => serde_json::json!({"version":"1.2.3","sha512":"a".repeat(128),"url":"https://storage.googleapis.com/antigravity-public/antigravity-cli/test"}),
            };
            Some(serde_json::to_vec(&body).unwrap())
        });
        if provider != ProviderKind::Antigravity || agy_platform().is_some() {
            assert_eq!(release.as_deref(), Some(if provider.is_opencode() { minimum } else { "1.2.3" }), "{provider:?}");
        }
        assert_eq!(lookup(provider, Method::Other, "latest", |_| Some(br#"{"id":"other","name":"wrong","version":"1.2.3","tag_name":"v1.2.3/../other"}"#.to_vec())), None);
        if !provider.managed_cli() {
            assert_eq!(lookup(provider, Method::Native, "latest", |_| Some(b"1.2.3".to_vec())), None);
            let ProviderKind::Acp(agent) = provider else { continue };
            assert_eq!(parse_version(provider, format!("{} 1.2.3", agent.program()).as_bytes()).as_deref(), Some("1.2.3"));
            assert_eq!(parse_version(provider, b"wrong 1.2.3"), None);
            assert_eq!(parse_version(provider, b"1.2.3\nextra"), None);
        }
    }
}

#[test]
fn acp_launcher_versions_match_the_selected_cli() {
    let kimi = ProviderKind::Kimi;
    let vibe = ProviderKind::Acp(AcpAgent::Vibe);
    assert_eq!(parse_version(kimi, b"2.12.0\n").as_deref(), Some("2.12.0"));
    assert_eq!(parse_version(kimi, b"2.12.1-canary.20270101000000-0abc123\n").as_deref(), Some("2.12.1-canary.20270101000000-0abc123"));
    for text in ["kimi, version 1.52.0", "kimi 2.12.0", "v24.15.0", "2.12.0\nextra", "2.12.0-canary.a b", "2.12"] {
        assert_eq!(parse_version(kimi, text.as_bytes()), None, "{text}");
    }
    assert_eq!(parse_version(vibe, b"vibe-acp.exe 3.2.10\r\n").as_deref(), Some("3.2.10"));
    assert_eq!(parse_version(vibe, b"kimi, version 2.12.0"), None);
    assert_eq!(parse_version(kimi, b"vibe-acp.exe 3.2.10"), None);
}

#[test]
fn kimi_reads_the_release_from_the_channel_that_installed_it() {
    let kimi = ProviderKind::Kimi;
    assert_eq!(kimi.cli_support().minimum, "2.12.0");
    let native = lookup(kimi, Method::Native, "latest", |url| (url == "https://cdn.kimi.com/kimi-code/latest").then(|| b"2.13.0\n".to_vec()));
    assert_eq!(native.as_deref(), Some("2.13.0"));
    assert_eq!(lookup(kimi, Method::Native, "latest", |_| Some(b"<html>".to_vec())), None);
    let package = |entry: &str| serde_json::to_vec(&serde_json::json!({"name":"@moonshot-ai/kimi-code","version":"2.13.0","bin":{"kimi":entry}})).unwrap();
    for (entry, expected) in [("dist/main.mjs", Some("2.13.0")), ("other.mjs", None)] {
        let release = lookup(kimi, Method::Npm, "latest", |url| (url == "https://registry.npmjs.org/@moonshot-ai%2fkimi-code/latest").then(|| package(entry)));
        assert_eq!(release.as_deref(), expected);
    }
    let listing = |truncated| serde_json::to_vec(&serde_json::json!({"truncated":truncated,"tree":[{"path":"2.9.0","type":"tree"},{"path":"2.12.0","type":"tree"},{"path":"2.11.1","type":"tree"},{"path":"9.9.9","type":"blob"},{"path":"notes","type":"tree"}]})).unwrap();
    assert_eq!(winget_release(&listing(false)).as_deref(), Some("2.12.0"));
    assert_eq!(winget_release(&listing(true)), None);
    assert_eq!(channel(kimi, &Launch { program: Program::Named("kimi".into()), args: vec![], cwd: "/".into(), env: vec![] }, "2.12.1-canary.1"), None);
}

#[test]
fn preview_cli_checks_do_not_cross_channels_or_offer_automatic_installation() {
    let provider = ProviderKind::Acp(AcpAgent::DeepSeek);
    assert!(provider.cli_below_minimum("0.4.0-beta.5"));
    assert!(provider.cli_below_minimum("0.4.0-rc.0"));
    assert!(!provider.cli_below_minimum("0.4.0-rc.10"));
    assert!(!provider.cli_below_minimum("0.4.0"));
    let manifest = |_: &str| Some(br#"{"name":"@deepseek-ai/dsh","bin":{"dsh":"lib/bin.js"},"version":"0.4.0-rc.10"}"#.to_vec());
    let mut report = Report { executable: "dsh".into(), installed: Some("0.4.0-rc.2".into()), latest: lookup(provider, Method::Other, "rc", manifest), method: Method::Other, channel: Some("rc".into()), issue: Some(Issue::Manual), ticket: None };
    assert!(report.available());
    assert!(lookup(provider, Method::Other, "latest", manifest).is_none());
    for version in ["0.4.0-rc.2", "0.5.0-alpha.1", "0.4.0-rc.03", "0.3.9", "0.4.0-rc.3.2"] {
        report.latest = Some(version.into());
        assert!(!report.available());
    }
    report.latest = Some("0.4.0".into());
    assert!(report.available());
    report.method = Method::Npm;
    assert!(!report.available());
}

#[test]
fn unverified_versions_do_not_trigger_notifications() {
    for value in ["1.2", "1.2.3-beta.1", "1.2.3\n", "v1.2.3", "1.2.03"] {
        let data = serde_json::to_vec(&serde_json::json!({"id":"opencode","version":value})).unwrap();
        assert_eq!(manifest_version(&data, "id", "opencode", None, "latest"), None);
    }
}

#[test]
fn antigravity_uses_only_an_official_single_version_manifest() {
    let mut manifest = serde_json::json!({"version":"1.6.7", "url":"https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.7-test/windows-x64/cli_windows_x64.exe", "sha512":"a".repeat(128)});
    assert_eq!(agy_release(&serde_json::to_vec(&manifest).unwrap()).as_deref(), Some("1.6.7"));
    for (key, value) in [("version", "1.6.7\nother"), ("url", "https://example.invalid/agy"), ("sha512", "invalid")] {
        let previous = manifest[key].take();
        manifest[key] = value.into();
        assert!(agy_release(&serde_json::to_vec(&manifest).unwrap()).is_none());
        manifest[key] = previous;
    }
}

#[test]
fn respects_claude_stable_floor_and_explicit_disable() {
    let pick = |json| selected(serde_json::from_str(json).unwrap(), "2.1.347");
    assert_eq!(pick("{}"), Some("latest"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.347"}"#), Some("stable"));
    assert_eq!(pick(r#"{"autoUpdatesChannel":"stable","minimumVersion":"2.1.350"}"#), None);
    assert_eq!(pick(r#"{"autoUpdatesChannel":"custom"}"#), None);
    assert_eq!(pick(r#"{"env":{"DISABLE_UPDATES":"1"}}"#), None);
}
