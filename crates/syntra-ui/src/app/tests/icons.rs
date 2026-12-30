use super::*;
use crate::{prepare_icon, resize_rgba};

fn image(w: u32, h: u32) -> DecodedImage {
    DecodedImage { width: w, height: h, original: (w, h), rgba: vec![255; (w * h * 4) as usize] }
}

#[test]
fn scaled_icons_keep_aspect_alpha_and_original_dimensions() {
    let IconState::Scaled(variants) = prepare_icon(image(256, 128)) else { panic!() };
    let mut sizes = variants.iter().map(|v| v.width).collect::<Vec<_>>();
    sizes.sort_unstable();
    assert_eq!(sizes, crate::icon::SIDES);
    for v in variants {
        assert_eq!(v.width, 2 * v.height);
        assert_eq!(v.original, (256, 128));
        assert_eq!(v.rgba.len(), (v.width * v.height * 4) as usize);
    }
    let IconState::Scaled(small) = prepare_icon(image(12, 12)) else { panic!() };
    assert_eq!(small, [image(12, 12)]);
    let mixed = resize_rgba(vec![255, 0, 0, 0, 128, 255, 255, 255], (2, 1), (1, 1));
    assert_eq!(mixed, Some(vec![128, 255, 255, 128]));
    assert_eq!(resize_rgba(vec![], (2, 1), (1, 1)), None);
}

#[test]
fn stale_restore_and_late_alternatives_do_not_replace_new_selection() {
    let mut a = scene(1);
    let id = ProjectId(1);
    a.update(Update::ProjectIcon { project: id, icon: prepare_icon(image(64, 64)) });
    let mut g = frame(&mut a, 1280.);
    let first = a.icons[&id].key;
    assert!(g.textures.get(first).is_some());
    a.update(Update::ProjectIcon { project: id, icon: prepare_icon(image(32, 32)) });
    a.update(Update::RestoredIcons(vec![(id, first, IconState::None)]));
    apply_all(&mut a);
    a.frame(&mut g, info(1280., 720.));
    assert_ne!(a.icons[&id].key, first);
    assert!(g.textures.get(first).is_none());
    let mut cx = Window::default();
    a.run(Action::Open(Panel::ProjectIcons(id)), Rect::default(), &mut cx);
    let choice = IconChoice { info: IconInfo { manual: false, path: "ic_launcher.xml".into(), format: "VectorDrawable".into(), original: (108, 108) }, preview: image(32, 32) };
    a.update(Update::IconChoices { project: ProjectId(2), choices: vec![choice.clone()] });
    a.frame(&mut g, info(1280., 720.));
    assert!(a.icon_previews.is_empty());
    a.update(Update::IconChoices { project: id, choices: vec![choice] });
    a.frame(&mut g, info(1280., 720.));
    let preview = a.icon_previews[0];
    assert!(g.textures.get(preview).is_some());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.frame(&mut g, info(1280., 720.));
    assert!(a.icon_previews.is_empty());
    assert!(g.textures.get(preview).is_none());
}

#[test]
fn sidebar_drop_accepts_one_supported_icon_and_never_attaches_it_to_a_chat() {
    let mut a = scene(1);
    frame(&mut a, 1280.);
    let id = ProjectId(1);
    let r = button(&a, &Action::Expand(id));
    let mut cx = Window::default();
    for files in [vec!["bad.txt"], vec!["a.png", "b.png"], vec!["capsule.XML"]] {
        a.event(Event::Files { x: r.x + r.w * 0.5, y: r.y + r.h * 0.5, phase: DropPhase::Drop, paths: files.iter().map(Into::into).collect() }, &mut cx);
        assert!(!a.effects.iter().any(|e| matches!(e, Effect::AttachFiles { .. })));
        assert_eq!(a.effects.iter().any(|e| matches!(e,Effect::SetProjectIcon{project,source:Some(path)} if *project==id&&path==Path::new("capsule.XML"))), files == ["capsule.XML"]);
    }
}
