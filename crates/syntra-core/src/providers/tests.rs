#![allow(clippy::unwrap_used)]
use super::*;
use crate::event::AcpAgent;

#[test]
fn antigravity_keeps_the_requested_access_and_never_gains_full() {
    use PermissionMode::*;
    let p = ProviderKind::ANTIGRAVITY;
    for (current, expected) in [(Ask, Ask), (Plan, Plan), (AcceptEdits, AcceptEdits), (Auto, Auto), (ReadOnly, Plan), (Full, Ask)] {
        for inherited in [false, true] {
            assert_eq!(p.switched_access(current, inherited), expected);
        }
    }
    for agent in AcpAgent::ALL.iter().filter(|agent| **agent != AcpAgent::Antigravity) {
        assert_eq!(ProviderKind::Acp(*agent).switched_access(Plan, true), Ask);
    }
}

#[test]
fn new_chats_start_with_the_default_access() {
    use PermissionMode::*;
    for (default, antigravity) in [(DefaultAccess::Ask, Ask), (DefaultAccess::AcceptEdits, AcceptEdits), (DefaultAccess::Plan, Plan), (DefaultAccess::Full, Ask)] {
        let settings = Settings { default_access: default, ..serde_json::from_str("{}").unwrap() };
        assert_eq!(settings.for_new_chat(ProviderKind::ANTIGRAVITY, &[]).permissions, antigravity);
        assert_eq!(settings.for_new_chat(ProviderKind::Acp(AcpAgent::Qwen), &[]).permissions, Ask);
        for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode] {
            assert_eq!(settings.for_new_chat(provider, &[]).permissions, default.into());
        }
    }
}
