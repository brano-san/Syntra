use super::*;
use syntra_core::history::{Listing, Preview};
use syntra_core::statistics::{Group, Report};

#[test]
fn queue_charges_dynamic_payloads_against_the_byte_limit() {
    let app = scene(1);
    let session = app.current().unwrap();
    let meta = app.chats[&session].meta.clone();
    let bytes = 64 * 1024;
    let text = "x".repeat(bytes);
    let draft = Draft { text: text.clone(), ..Default::default() };
    let stored = StoredSession { meta: meta.clone(), revision: 1, blocks: 0, workers: Workers::default(), draft: draft.clone(), view: ViewState::default() };
    let mut report = Report::default();
    report.models.insert("test".into(), Group { label: text.clone(), ..Default::default() });
    let row = Preview {
        lineage: Default::default(),
        provider: meta.provider,
        file: meta.root,
        source: HistorySource { session: "test".into(), directory: String::new(), profile: 0, agent: None },
        title: text.clone(),
        model: None,
        date: None,
        at_ms: 0,
        last_activity_ms: 0,
        count: None,
        size: 0,
        damaged: false,
    };
    let mut layout = Layout::new();
    let tab = layout.open_tab(layout.focused(), 0).unwrap();
    layout.set_drafts(vec![syntra_core::layout::TabDraft { tab, provider: meta.provider, login: None, target: Target::Local, settings: Default::default(), inherited_access: true, inherited_model: true, draft }]);
    for update in [
        Update::Leaf { session, stream: Scope::Foreground, block: BlockId(0), leaf: Leaf::Text, revision: 1, from: 0, text: text.as_str().into(), total: bytes as u64 },
        Update::Utility { request: 1, result: Ok(text.as_str().into()), logout: None },
        Update::Utility { request: 2, result: Err(text.clone()), logout: None },
        Update::HistoryHits { query: String::new(), hits: vec![HistoryHit { session, block: None, excerpt: text }], complete: true },
        Update::SessionHits { session, query: String::new(), blocks: vec![BlockId(0); bytes / size_of::<BlockId>()], complete: true },
        Update::Statistics { request: 3, report: Some(Arc::new(report)) },
        Update::ImportListing { request: 4, listing: Listing { rows: vec![Arc::new(row)], ..Default::default() } },
        Update::Imported { request: 5, session: Some(Box::new(stored.clone())), warnings: 0 },
        Update::Loaded(Box::new(Snapshot { sessions: vec![stored], ..Default::default() })),
        Update::Loaded(Box::new(Snapshot { layout: Some(layout), ..Default::default() })),
    ] {
        let mut a = App::new(false);
        a.update(update);
        assert!(a.queued_bytes >= size_of::<Update>() + bytes);
        a.drain();
        assert_eq!(a.queued_bytes, 0);
    }
}
