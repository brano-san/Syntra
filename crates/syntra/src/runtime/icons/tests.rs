#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use std::fs;
use std::time::Instant;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("syntra-icons-{}", syntra_core::ids::NativeId::unique().as_str()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }
    fn files(&self) -> Files {
        Files::new(&self.0).unwrap()
    }
    fn project(&self) -> syntra_core::records::Project {
        syntra_core::records::Project {
            id: ProjectId::fresh(),
            name: "Sample".into(),
            collapsed: false,
            archived: false,
            order: 1,
            icon_revision: 0,
            has_icon: false,
            workspaces: vec![syntra_core::records::Workspace { id: syntra_core::ids::WorkspaceId::fresh(), root: TargetPath { target: Target::Local, path: self.0.to_str().unwrap().into() } }],
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path()) && self.0.file_name().unwrap().to_string_lossy().starts_with("syntra-icons-") {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

const CAPSULE: &[u8] = include_bytes!("../../../tests/fixtures/capsule.xml");
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100" fill="#2277cc"/></svg>"##;

#[test]
fn foreground_has_optical_margin_and_separated_segments_at_small_sizes() {
    let f = Fixture::new();
    f.put("ic_launcher_foreground.xml", CAPSULE);
    let r = Candidate { path: "ic_launcher_foreground.xml".into(), score: 0, layers: None }.load(&mut f.files(), true).unwrap();
    assert_eq!(r.info.format, "VectorDrawable");
    assert_eq!(r.info.original, (108, 108));
    let IconState::Scaled(variants) = syntra_ui::prepare_icon(r.icon) else { panic!() };
    for side in [16, 20, 24, 28, 32, 40, 48, 64] {
        let v = variants.iter().find(|i| i.width == side).unwrap();
        let a = |x: u32, y: u32| v.rgba[((y * side + x) * 4 + 3) as usize];
        let bounds = (0..side).filter(|x| (0..side).any(|y| a(*x, y) > 96)).collect::<Vec<_>>();
        let coverage = bounds.len() as f32 / side as f32;
        assert!((0.73..0.92).contains(&coverage), "{side}: {coverage}");
        assert!((bounds[0] + *bounds.last().unwrap()).abs_diff(side - 1) <= 1);
        assert!(a(0, 0) == 0 && a(side / 8, side / 8) == 0);
        assert!(a(side / 4, side * 3 / 4) > 170 && a(side * 3 / 4, side / 4) > 170);
        let gap = (0..=side / 12 + 1).map(|d| a(side / 2 + d, side / 2 - d).min(a(side / 2 + d, side / 2 - d - 1))).min().unwrap();
        assert!(gap < 185, "{side}: {gap}");
    }
}

#[test]
fn only_safe_local_resource_paths_can_be_read() {
    let f = Fixture::new();
    f.put("assets/icon.svg", SVG);
    f.put("auth.json", b"");
    let mut files = f.files();
    for path in ["../icon.png", "assets/../auth.json", "https://example.test/1", "auth.json", "icon.png:secret", "/tmp/icon.svg"] {
        assert!(files.read(Path::new(path), 65536).is_err());
    }
    assert!(files.read(Path::new("assets/icon.svg"), 12).is_err());
    assert_eq!(files.read(Path::new("assets/icon.svg"), 65536).unwrap(), SVG.as_bytes());
    fs::hard_link(f.0.join("assets/icon.svg"), f.0.join("linked.svg")).unwrap();
    assert!(files.read(Path::new("linked.svg"), 65536).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.0.join("assets"), f.0.join("other")).unwrap();
        assert!(files.read(Path::new("other/icon.svg"), 65536).is_err());
        assert!(files.list(Path::new("other")).is_empty());
    }
}

#[test]
fn candidate_priority_uses_complete_images_and_ignores_unrelated_edits() {
    let f = Fixture::new();
    f.put("assets/icon.svg", SVG);
    f.put("favicon.png", b"not an image");
    f.put("docs/icon.svg", SVG);
    f.put("icon.xml", b"<manifest/>");
    let mut files = f.files();
    let choices = gallery(&mut files);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].info.path, "assets/icon.svg");
    assert_eq!(choices[0].preview.width, 96);
    let muted = files.dependencies;
    f.put("unrelated.txt", "not an icon");
    assert!(!f.files().changed(&muted));
    f.put("assets/icon.svg", SVG.replace("#2277cc", "red"));
    assert!(f.files().changed(&muted));
}

#[test]
fn relative_cache_survives_relocation_and_tracks_nested_resources() {
    let f = Fixture::new();
    f.put("app/src/main/AndroidManifest.xml", r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/custom"/></manifest>"#);
    f.put("app/src/main/res/mipmap-anydpi-v26/custom.xml", r#"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><foreground android:drawable="@drawable/capsule"/><background android:drawable="@color/bg"/></adaptive-icon>"#);
    f.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    let colors = "app/src/main/res/values/colors.xml";
    f.put(colors, r#"<resources><color name="bg">#336699</color></resources>"#);
    let mut files = f.files();
    let icon = ranked(&mut files, false).remove(0);
    assert_eq!(icon.info.format, "AdaptiveIcon");
    let saved = Saved { retry: None, info: Some(icon.info), layers: None, dependencies: files.dependencies, external: false };
    let json = serde_json::to_vec(&saved).unwrap();
    let restored: Saved = serde_json::from_slice(&json).unwrap();
    let other = Fixture::new();
    fs::rename(f.0.join("app"), other.0.join("app")).unwrap();
    assert!(!other.files().changed(&restored.dependencies));
    other.put(colors, r#"<resources><color name="bg">#f0a</color></resources>"#);
    assert!(other.files().changed(&restored.dependencies));
    let mut updated = other.files();
    assert_ne!(ranked(&mut updated, false).remove(0).icon.rgba, icon.icon.rgba);
    other.put("app/src/main/res/drawable/capsule.xml", b"<unfinished");
    assert!(other.files().changed(&updated.dependencies));
    let png = super::super::image::encode_png(&icon.icon).unwrap();
    let cached = super::super::image::icon(&png).unwrap();
    assert_eq!(cached.rgba, icon.icon.rgba);
}

#[test]
fn projects_with_same_filename_do_not_share_state() {
    let a = Fixture::new();
    let b = Fixture::new();
    a.put("icon.svg", SVG);
    b.put("icon.svg", SVG.replace("#2277cc", "red"));
    let first = std::thread::spawn(move || ranked(&mut a.files(), false).remove(0).icon);
    let second = ranked(&mut b.files(), false).remove(0).icon;
    assert_ne!(first.join().unwrap().rgba, second.rgba);
}

#[test]
fn automatic_check_is_debounced_and_not_rescheduled_for_external_files() {
    let f = Fixture::new();
    let p = f.project();
    let now = Instant::now();
    let mut m = Monitor::new(std::slice::from_ref(&p), now);
    assert!(m.next(now).is_none());
    let now = now + std::time::Duration::from_secs(1);
    assert_eq!(m.next(now), Some(p.id));
    let mut saved = Saved { retry: None, info: None, dependencies: Vec::new(), layers: None, external: false };
    m.finish(p.id, Outcome { saved: Arc::new(saved.clone()), write: None, changed: true, notify: false }, now);
    assert_eq!(m.next(now + std::time::Duration::from_millis(300)), None);
    assert_eq!(m.next(now + std::time::Duration::from_millis(400)), Some(p.id));
    assert!(m.task(p.id, true, false).settled);
    saved.external = true;
    m.finish(p.id, Outcome { saved: Arc::new(saved), write: None, changed: false, notify: false }, now);
    assert!(m.deadline().is_none());
}

#[test]
#[ignore = "measure project icon discovery on a local disk"]
fn icon_cost() {
    let f = Fixture::new();
    for dir in ["target", "node_modules", "vendor", ".git", "build"] {
        for n in 0..400 {
            f.put(&format!("{dir}/assets/{n}.svg"), SVG);
        }
    }
    f.put("app/src/main/AndroidManifest.xml", r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/capsule"/></manifest>"#);
    f.put("app/src/main/res/mipmap-anydpi-v26/capsule.xml", r#"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><foreground android:drawable="@drawable/capsule"/><background android:drawable="@color/bg"/></adaptive-icon>"#);
    f.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    f.put("app/src/main/res/values/colors.xml", r#"<resources><color name="bg">#4477aa</color></resources>"#);
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    let mut check = Vec::new();
    for _ in 0..50 {
        let start = Instant::now();
        let mut files = f.files();
        let source = ranked(&mut files, false).remove(0);
        let png = super::super::image::encode_png(&source.icon).unwrap();
        std::hint::black_box(syntra_ui::prepare_icon(source.icon));
        cold.push(start.elapsed());
        let start = Instant::now();
        std::hint::black_box(syntra_ui::prepare_icon(super::super::image::icon(&png).unwrap()));
        warm.push(start.elapsed());
        let watched = files.watches(false, false);
        let start = Instant::now();
        assert!(!f.files().changed(&watched));
        check.push(start.elapsed());
    }
    for (name, mut samples) in [("discover", cold), ("cached", warm), ("check", check)] {
        let first = samples[0];
        samples.sort_unstable();
        println!("{name} first={first:?} median={:?} p95={:?} maximum={:?}", samples[24], samples[47], samples[49]);
    }
}

#[test]
fn broken_manifest_choice_keeps_cached_pixels_until_resource_returns() {
    let f = Fixture::new();
    let manifest = "app/src/main/AndroidManifest.xml";
    let declaration = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:icon="@drawable/brand"/></manifest>"#;
    let brand = "app/src/main/res/drawable/brand.xml";
    let fallback = "app/src/main/res/drawable/ic_launcher.xml";
    f.put(manifest, declaration);
    f.put(brand, CAPSULE);
    f.put(fallback, CAPSULE);
    let mut files = f.files();
    let prior = refresh(&mut files, None, true, false).unwrap().unwrap();
    assert_eq!(prior.info.path, brand);
    let mut saved = Saved { retry: None, info: Some(prior.info), dependencies: files.watches(false, false), layers: None, external: false };
    for broken in [Some("<vector"), None] {
        if let Some(data) = broken {
            f.put(brand, data)
        } else {
            fs::remove_file(f.0.join(brand)).unwrap()
        }
        let mut files = f.files();
        assert!(files.changed(&saved.dependencies));
        assert!(refresh(&mut files, Some(&saved), true, true).is_err());
        saved.retry = Some(files.watch_unavailable(&saved));
        assert!(!f.files().changed(saved.retry.as_ref().unwrap()));
    }
    assert_eq!(refresh(&mut f.files(), None, true, false).unwrap().unwrap().info.path, fallback);
    f.put(brand, CAPSULE);
    assert!(f.files().changed(&saved.dependencies));
    assert_eq!(refresh(&mut f.files(), Some(&saved), true, true).unwrap().unwrap().info.path, brand);
    fs::remove_file(f.0.join(brand)).unwrap();
    f.put(manifest, declaration.replace("brand", "ic_launcher"));
    assert_eq!(refresh(&mut f.files(), Some(&saved), true, true).unwrap().unwrap().info.path, fallback);
}

#[test]
fn metadata_cannot_point_to_private_configuration_files() {
    let f = Fixture::new();
    for file in ["secrets.xml", "api_keys.xml", "google-services.xml", "private_key.xml"] {
        f.put(file, "<resources/>");
        assert!(f.files().read(Path::new(file), 100).is_err());
    }
    f.put("index.html", r#"<link rel="manifest" href="/other.json">"#);
    f.put("other.json", r#"{"icons":[{"src":"hidden.svg"}]}"#);
    f.put("hidden.svg", SVG);
    assert!(gallery(&mut f.files()).is_empty());
}

#[test]
fn missing_new_layers_are_observed_before_the_first_valid_render() {
    let f = Fixture::new();
    let xml = "app/src/main/res/mipmap-anydpi-v26/launcher.xml";
    let foreground = "app/src/main/res/drawable/brand.xml";
    let manifest = "app/src/main/AndroidManifest.xml";
    let declaration = r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:icon="@mipmap/launcher"/></manifest>"#;
    let adaptive = r#"<adaptive-icon xmlns:a="http://schemas.android.com/apk/res/android"><background a:drawable="@android:color/white"/><foreground a:drawable="@drawable/brand"/></adaptive-icon>"#;
    f.put(manifest, declaration);
    f.put(xml, adaptive);
    f.put(foreground, CAPSULE);
    let mut files = f.files();
    let mut prior = refresh(&mut files, None, true, false).unwrap().unwrap().info;
    prior.manual = true;
    let mut saved = Saved { retry: None, info: Some(prior), dependencies: files.watches(false, false), layers: None, external: false };
    f.put(xml, adaptive.replace("brand", "brand_new"));
    let mut files = f.files();
    assert!(refresh(&mut files, Some(&saved), true, true).is_err());
    let watches = files.watch_unavailable(&saved);
    assert!(!f.files().changed(&watches));
    f.put("app/src/main/res/drawable/brand_new.xml", CAPSULE);
    assert!(f.files().changed(&watches));
    assert!(refresh(&mut f.files(), Some(&saved), true, true).is_ok());
    saved.info.as_mut().unwrap().manual = false;
    fs::remove_file(f.0.join(xml)).unwrap();
    f.put(manifest, declaration.replace("launcher", "new_launcher"));
    let mut files = f.files();
    assert!(refresh(&mut files, Some(&saved), true, true).is_err());
    saved.retry = Some(files.watch_unavailable(&saved));
    let new_path = "app/src/main/res/mipmap-anydpi-v26/new_launcher.xml";
    f.put(new_path, adaptive);
    assert!(f.files().changed(saved.retry.as_ref().unwrap()));
    assert_eq!(refresh(&mut f.files(), Some(&saved), true, true).unwrap().unwrap().info.path, new_path);
}
