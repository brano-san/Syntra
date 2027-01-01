#![allow(clippy::unwrap_used)]

use syntra_core::event::{AcpAgent, ProviderKind};

#[test]
fn every_stored_provider_code_and_name_is_fixed() {
    let stored = [(0, "claude"), (1, "codex"), (2, "open_code"), (3, "qwen"), (4, "kimi"), (5, "vibe"), (6, "antigravity"), (7, "devin"), (8, "grok"), (9, "mimo"), (10, "mini_max"), (11, "deep_seek"), (12, "muse"), (13, "zcode")];
    let mut providers = Vec::new();
    for (code, name) in stored {
        let provider: ProviderKind = postcard::from_bytes(&[code]).unwrap();
        assert_eq!(postcard::to_stdvec(&provider).unwrap(), [code]);
        assert_eq!(serde_json::to_value(provider).unwrap(), name);
        assert_eq!(serde_json::from_value::<ProviderKind>(name.into()).unwrap(), provider);
        providers.push(provider);
    }
    assert!(postcard::from_bytes::<ProviderKind>(&[stored.len() as u8]).is_err());
    for provider in AcpAgent::ALL.iter().map(|agent| ProviderKind::Acp(*agent)).chain([ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode]) {
        assert!(providers.contains(&provider), "{provider:?}");
    }
}
