#![allow(clippy::unwrap_used)]
use syntra_core::{
    event::Scope,
    ids::{SessionId, WindowId},
    layout::Node,
    transcript::Body,
};
use syntra_lab::seed::Seed;
use syntra_store::Store;
use std::fs;

#[test]
fn reproducible_layout_and_history() {
    let path = std::env::temp_dir().join(format!("syntra-seed-test-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let mut previous = None;
    for name in ["a", "b"] {
        let folder = path.join(name);
        let seed = Seed { words: 3123, sessions: 24, large: 1 };
        seed.create(&folder).unwrap();
        assert!(seed.create(&folder).is_err());
        let store = Store::open(folder.join("syntra.db")).unwrap();
        let data = store.snapshot().unwrap().wait().unwrap();
        assert_eq!((data.projects.len(), data.sessions.len(), data.layouts.len()), (4, 24, 1));
        assert!(data.sessions.iter().all(|chat| chat.blocks > 0 && !chat.interrupted));
        let (window, layout) = &data.layouts[0];
        assert_eq!(*window, WindowId(1));
        let Node::Split(split) = layout.root() else { unreachable!() };
        assert_eq!(split.children.len(), 4);
        for (i, pane) in split.children.iter().enumerate() {
            let Node::Pane(pane) = pane else { unreachable!() };
            assert_eq!(pane.tabs.len(), 6);
            assert_eq!(layout.tab(pane.active.unwrap()).unwrap().session, Some(SessionId(100 + i as u64)));
        }
        let page = store.blocks(SessionId(100), Scope::Foreground, 0..256).unwrap().wait().unwrap();
        let texts: Vec<_> = page
            .blocks
            .iter()
            .filter_map(|b| match &b.body {
                Body::Assistant { text, complete: true, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts.iter().map(|t| t.split_whitespace().count()).sum::<usize>(), seed.words);
        let sample = (layout.clone(), texts.join("\n"));
        if let Some(first) = previous.as_ref() {
            assert_eq!(first, &sample);
        }
        previous = Some(sample);
    }
    assert!(Seed { words: 1, sessions: 3, large: 1 }.create(&path.join("bad")).is_err());
    assert!(!path.join("bad").exists());
    fs::remove_dir_all(path).unwrap();
}
