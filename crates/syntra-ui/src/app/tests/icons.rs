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
fn an_evicted_icon_is_restored_once_when_it_is_drawn_again() {
    let mut a = scene(1);
    let id = ProjectId(2);
    a.update(Update::ProjectIcon { project: id, icon: prepare_icon(image(64, 64)) });
    let mut g = frame(&mut a, 1280.);
    let key = a.icons[&id].key;
    let drawn = |a: &App, g: &Gfx<TestText>| g.textures.visible_keys().any(|key| key == a.icons[&id].key || a.icons[&id].keys().skip(1).any(|own| own == key));
    assert!(drawn(&a, &g));
    a.settings.sidebar_open = false;
    a.frame(&mut g, info(1280., 720.));
    g.textures.set_budget(0);
    g.textures.begin_frame();
    g.textures.set_budget(96 << 20);
    a.take_effects();
    a.frame(&mut g, info(1280., 720.));
    let requests = |a: &mut App| a.take_effects().into_iter().filter_map(|e| if let Effect::RestoreIcons(icons) = e { Some(icons) } else { None }).flatten().collect::<Vec<_>>();
    assert!(requests(&mut a).is_empty());
    a.settings.sidebar_open = true;
    let mut restored = vec![];
    for _ in 0..5 {
        a.frame(&mut g, info(1280., 720.));
        restored.extend(requests(&mut a));
    }
    assert_eq!(restored, [(id, key)]);
    a.update(Update::RestoredIcons(vec![(id, key, prepare_icon(image(64, 64)))]));
    for _ in 0..3 {
        a.frame(&mut g, info(1280., 720.));
    }
    assert!(drawn(&a, &g));
    assert!(requests(&mut a).is_empty());
}

#[test]
fn an_icon_that_never_fits_is_not_requested_in_a_loop() {
    let mut a = scene(1);
    let id = ProjectId(2);
    let mut g = Gfx::new(TestText, 1024);
    g.textures.set_budget(0);
    a.update(Update::ProjectIcon { project: id, icon: prepare_icon(image(64, 64)) });
    for _ in 0..5 {
        a.frame(&mut g, info(1280., 720.));
    }
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::RestoreIcons(_))));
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

#[test]
fn an_icon_whose_small_variant_fits_is_restored_and_leaves_no_record_behind() {
    let mut a = scene(1);
    let id = ProjectId(2);
    let mut g = Gfx::new(TestText, 1024);
    g.textures.set_budget(6000);
    a.settings.sidebar_open = true;
    for _ in 0..20 {
        a.update(Update::ProjectIcon { project: id, icon: prepare_icon(image(128, 128)) });
        a.frame(&mut g, info(1280., 720.));
    }
    assert!(a.icon_requests.len() <= 1, "{}", a.icon_requests.len());
    let icon = a.icons[&id];
    assert!(g.textures.get(icon.key).is_none());
    assert!(g.textures.visible_keys().any(|key| key != icon.key && icon.keys().any(|own| own == key)));
    a.take_effects();
    a.settings.sidebar_open = false;
    a.frame(&mut g, info(1280., 720.));
    g.textures.set_budget(0);
    g.textures.begin_frame();
    g.textures.set_budget(6000);
    a.settings.sidebar_open = true;
    let mut restored = vec![];
    for _ in 0..3 {
        a.frame(&mut g, info(1280., 720.));
        restored.extend(a.take_effects().into_iter().filter_map(|e| if let Effect::RestoreIcons(icons) = e { Some(icons) } else { None }).flatten());
    }
    assert_eq!(restored, [(id, icon.key)]);
}
