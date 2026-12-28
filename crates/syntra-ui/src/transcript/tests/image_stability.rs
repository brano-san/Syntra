use super::*;
use syntra_core::transcript::Patch;

fn previews(t: &mut Test) -> Vec<u64> {
    t.out
        .drain(..)
        .filter_map(|effect| match effect {
            Effect::DecodeImage { key, .. } => Some(key),
            _ => None,
        })
        .collect()
}

fn replace(t: &mut Test, text: &str, revision: u32) {
    let mut block = prose(0, text);
    Arc::make_mut(&mut block).revision = revision;
    let applied = t.doc.apply(Patch::Put { meta: BlockMeta::of(&block), block });
    t.view.sync(applied, &t.doc);
    t.frame();
}

#[test]
fn markdown_stream_preserves_pixels_and_coalesces_repeated_references() {
    let mut text = "![first](one.png)\n\n![second](two.png)\n\n![repeat](one.png)\n\nAnswer".to_owned();
    let mut start = prose(0, &text);
    if let Body::Assistant { complete, .. } = &mut Arc::make_mut(&mut start).body {
        *complete = false;
    }
    let mut t = Test::new(vec![start]);
    t.area.h = 960.;
    t.view.set_provider(ProviderKind::Codex);
    t.frame();
    let keys = previews(&mut t);
    assert_eq!(keys.len(), 2);
    append(&mut t, &mut text, 2, " continues");
    assert!(previews(&mut t).is_empty());
    let ids = keys.iter().map(|&key| t.gfx.textures.insert(key, 1, 1, vec![255; 4]).unwrap()).collect::<Vec<_>>();
    for revision in 3..103 {
        t.area.w = 480. + (revision % 30) as f32;
        append(&mut t, &mut text, revision, " x");
        let draws = t.gfx.dl.instances.iter().filter_map(|i| i.texture_id()).collect::<Vec<_>>();
        assert_eq!(draws, [ids[0], ids[1], ids[0]]);
        assert!(previews(&mut t).is_empty());
    }
    replace(&mut t, &format!("Preface\n\n{text}"), 103);
    assert!(previews(&mut t).is_empty());
    assert_eq!(t.gfx.textures.bytes(), 8);
}

#[test]
fn changed_path_root_or_target_does_not_reuse_ready_pixels_and_removed_images_stop_drawing() {
    let mut t = Test::new(vec![prose(0, "![one](one.png)")]);
    t.frame();
    let mut seen = HashSet::new();
    for n in 0..4 {
        match n {
            1 => replace(&mut t, "![one](two.png)", 2),
            2 => {
                t.root.path = "/other".into();
                t.frame();
            }
            3 => {
                t.root.target = Target::wsl("guid", "Ubuntu", "user");
                t.frame();
            }
            _ => {}
        }
        assert!(!t.gfx.dl.instances.iter().any(|i| i.texture_id().is_some()));
        let keys = previews(&mut t);
        assert_eq!(keys.len(), 1);
        assert!(seen.insert(keys[0]));
        t.gfx.textures.insert(keys[0], 1, 1, vec![255; 4]).unwrap();
        t.frame();
        assert!(t.gfx.dl.instances.iter().any(|i| i.texture_id().is_some()));
    }
    replace(&mut t, "Removed", 3);
    assert!(previews(&mut t).is_empty());
    assert!(!t.gfx.dl.instances.iter().any(|i| i.texture_id().is_some()));
}

#[test]
fn markdown_errors_survive_text_and_layout_updates_until_manual_retry() {
    for reason in ["NotFound", "InvalidData"] {
        let mut t = Test::new(vec![prose(0, "![missing](missing.png)")]);
        t.frame();
        let key = previews(&mut t)[0];
        let errors = [ImageInfo { key, width: 0, height: 0, error: Some(reason.into()) }];
        for revision in 2..40 {
            let mut block = prose(0, &format!("![missing](missing.png)\n\nMore {revision}"));
            Arc::make_mut(&mut block).revision = revision;
            let applied = t.doc.apply(Patch::Put { meta: BlockMeta::of(&block), block });
            t.view.sync(applied, &t.doc);
            t.render_at(1., true, 0, false, &errors);
            assert!(t.contains("Image unavailable") || t.contains("Unsupported image"));
            assert!(previews(&mut t).is_empty());
        }
        let retry = t.action(|a| matches!(a, Action::RetryImage(_)));
        t.event(Event::A11yInvoke(retry));
        assert_eq!(previews(&mut t), [key]);
    }
}

#[test]
fn rapid_scroll_and_return_reuse_all_resident_thumbnails() {
    let mut t = Test::new((0..30).map(|id| prose(id, &format!("![{id}]({id}.png)"))).collect());
    t.frame();
    let mut seen = HashSet::new();
    for dy in [2.75, -2.75, 2.75, -2.75] {
        for _ in 0..45 {
            replay_scroll(&mut t, dy, true);
            t.frame();
            for key in previews(&mut t) {
                assert!(seen.insert(key));
                t.gfx.textures.insert(key, 1, 1, vec![255; 4]).unwrap();
            }
        }
    }
    assert!(seen.len() > 20);
    assert_eq!(t.gfx.textures.bytes(), seen.len() * 4);
}
