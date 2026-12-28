#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use std::fs;
use syntra_core::ids::NativeId;

struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("syntra-discover-{}", NativeId::unique().as_str()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn set(&self, path: &str, data: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn scan(&self) -> Vec<Candidate> {
        candidates(&mut Files::new(&self.0).unwrap())
    }

    fn first(&self, expected: &str) {
        assert_eq!(self.scan().first().map(|c| c.path.clone()), Some(PathBuf::from(expected)));
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn actual_manifest_beats_foreign_launchers_and_unconfigured_assets() {
    let dir = Tree::new();
    dir.set("app/src/main/AndroidManifest.xml", r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:icon="@mipmap/production" a:roundIcon="@drawable/custom_round"/></manifest>"#);
    dir.set("app/src/main/res/mipmap-anydpi-v26/production.xml", "<adaptive-icon/>");
    dir.set("app/src/main/res/mipmap-xxxhdpi/production.png", "");
    dir.set("app/src/main/res/mipmap-mdpi/production.png", "");
    dir.set("app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml", "<adaptive-icon/>");
    dir.set("app/src/main/res/drawable/custom_round.xml", "<vector/>");
    dir.set("wear/src/main/AndroidManifest.xml", r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@drawable/clock"/></manifest>"#);
    dir.set("wear/src/main/res/drawable/clock.xml", "<vector/>");
    dir.set("assets/icon.svg", "");
    let candidates = dir.scan();
    let paths: Vec<_> = candidates.iter().map(|v| v.path.as_path()).collect();
    let index = |expected: &str| paths.iter().position(|p| *p == Path::new(expected)).unwrap();
    assert_eq!(index("app/src/main/res/mipmap-anydpi-v26/production.xml"), 0);
    assert!(index("app/src/main/res/mipmap-xxxhdpi/production.png") < index("app/src/main/res/mipmap-mdpi/production.png"));
    assert!(index("wear/src/main/res/drawable/clock.xml") < index("app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml"));
    assert!(index("app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml") < index("app/src/main/res/drawable/custom_round.xml"));
    assert!(index("app/src/main/res/drawable/custom_round.xml") < index("assets/icon.svg"));
}

#[test]
fn generated_flutter_launcher_and_android_resource_aliases() {
    let dir = Tree::new();
    dir.set("pubspec.yaml", "flutter_launcher_icons:\n  android: true\n  image_path: \"artwork/release.png\" # local asset\n");
    dir.set("artwork/release.png", "");
    dir.set("android/app/src/main/AndroidManifest.xml", r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/new_launcher"/></manifest>"#);
    dir.set("android/app/src/main/res/values/aliases.xml", r#"<resources><item name="new_launcher" type="mipmap">@drawable/real</item></resources>"#);
    dir.set("android/app/src/main/res/drawable-anydpi/real.xml", "<vector/>");
    dir.first("android/app/src/main/res/drawable-anydpi/real.xml");
    dir.set("android/app/src/main/AndroidManifest.xml", "<invalid/>");
    dir.first("artwork/release.png");
}

#[test]
fn android_fallback_combines_layers_only_when_the_background_exists() {
    let dir = Tree::new();
    let path = "src/main/res/drawable/ic_launcher_foreground.xml";
    dir.set(path, "<vector/>");
    dir.first(path);
    dir.set("src/main/res/values/colors.xml", r##"<resources><color name="ic_launcher_background">#234</color></resources>"##);
    let list = dir.scan();
    assert_eq!(list[0].path, Path::new("src/main/res"));
    assert_eq!(list[0].layers, Some(("@drawable/ic_launcher_foreground".into(), "@color/ic_launcher_background".into())));
    assert_eq!(list[1].path, Path::new(path));
}

#[test]
fn rust_workspace_metadata_resolves_inside_the_same_root() {
    let dir = Tree::new();
    dir.set("Cargo.toml", "[workspace]\nmembers=['crates/*']");
    dir.set("crates/syntra/Cargo.toml", "[package]\nname='syntra'\n[package.metadata.bundle]\nicon=['../../assets/icon/syntra.icns']");
    dir.set("assets/icon/syntra.ico", "");
    dir.set("assets/icon.png", "");
    dir.first("assets/icon/syntra.ico");
    dir.set("crates/syntra/Cargo.toml", "[package]\nname='syntra'\n[package.metadata.bundle]\nicon=['../../assets/production.png']");
    dir.set("assets/production.png", "");
    dir.first("assets/production.png");
}

#[test]
fn declaration_paths_are_project_local_even_on_non_windows_hosts() {
    let dir = Tree::new();
    for path in ["../other.ico", "/home/name/image.png", r"C:\Windows\App.ico", r"\\example\share\file.ico", "//localhost/name.ico", "https://example.com/icon.png", "icons/id.ico:secret"] {
        assert!(relative(Path::new(""), path).is_none());
    }
    dir.set("fake.csproj", r#"<Project><PropertyGroup><ApplicationIcon>..\private.ico</ApplicationIcon></PropertyGroup></Project>"#);
    dir.set("package.json", r#"{"build":{"icon":"https://example.org/a.png"}}"#);
    dir.set("index.html", r#"<!DOCTYPE html><head><!-- <link rel=icon href="trap.png"> --><script>let t='<link rel=icon href="trap.png">'</script><link href="//remote/image.png" rel=icon></head>"#);
    dir.set("trap.png", "");
    dir.set("remote/image.png", "");
    for folder in ["target", "dist", "out", "vendor", "fixtures", "obj", "tests", "node_modules", ".git", "docs", ".gradle", "bin", "build"] {
        dir.set(&format!("{folder}/fake.csproj"), "<Project><ApplicationIcon>marketing.ico</ApplicationIcon></Project>");
        dir.set(&format!("{folder}/marketing.ico"), "");
    }
    assert!(dir.scan().is_empty());
}

#[test]
fn electron_tauri_dotnet_and_native_assets_follow_static_configurations() {
    for (config, source, path) in [
        ("App/App.csproj", r#"<Project><PropertyGroup><ApplicationIcon>Images\Window.ico</ApplicationIcon></PropertyGroup></Project>"#, "App/Images/Window.ico"),
        ("TestApp.csproj", r#"<Project><ItemGroup><Resource Include="Images\TestApp.ico"/></ItemGroup></Project>"#, "Images/TestApp.ico"),
        ("Package.appxmanifest", r#"<Package xmlns:u="app"><u:VisualElements Square150x150Logo="Assets\Square.png"/></Package>"#, "Assets/Square.scale-200.png"),
        ("src-tauri/tauri.conf.json", r#"{"bundle":{"icon":["branding/custom.png"]}}"#, "src-tauri/branding/custom.png"),
        ("package.json", r#"{"build":{"win":{"icon":"build/custom.ico"}}}"#, "build/custom.ico"),
        ("forge.config.ts", "export default {packagerConfig: {icon:'logo/ship'}};", "logo/ship.ico"),
        ("electron-builder.yaml", "win:\n  icon: installer.ico\n", "build/installer.ico"),
        ("App.rc", r#"101 ICON DISCARDABLE "Icons\Window.ico""#, "Icons/Window.ico"),
        ("data/release.desktop", "[Desktop Entry]\nType=Application\nIcon=io.example.window\n", "assets/icon/hicolor/256x256/apps/io.example.window.png"),
        ("Cargo.toml", "[package]\nname='orbit'", "assets/icons/orbit.ico"),
        ("pubspec.yaml", "flutter_launcher_icons:\n  image_path_ios: art/release.png", "art/release.png"),
        ("src-tauri/Cargo.toml", "[package]\nname='app'", "src-tauri/icons/128x128@2x.png"),
    ] {
        let dir = Tree::new();
        dir.set(config, source);
        dir.set(path, "");
        dir.set("favicon.ico", "");
        let items = dir.scan();
        assert_eq!(items.first().map(|i| i.path.as_path()), Some(Path::new(path)), "{config}");
    }
}

#[test]
fn favicon_and_local_pwa_icons_follow_declared_public_paths() {
    let dir = Tree::new();
    dir.set("favicon.ico", "");
    dir.first("favicon.ico");
    dir.set("index.html", r#"<head><LINK sizes=any HREF='/brand/Mark.svg?cache=87' REL='shortcut icon'><link rel="manifest" href="/brand/App.webmanifest" /></head>"#);
    dir.set("public/brand/Mark.svg", "");
    dir.first("public/brand/Mark.svg");
    dir.set("public/brand/App.webmanifest", r#"{"icons":[{"src":"Theme.png","purpose":"monochrome"},{"src":"Live.png","purpose":"any maskable"}]}"#);
    dir.set("public/brand/Theme.png", "");
    dir.set("public/brand/Live.png", "");
    dir.first("public/brand/Live.png");
}

#[test]
fn invalid_manifests_do_not_prevent_bounded_recovery() {
    let dir = Tree::new();
    dir.set("package.json", "{");
    dir.set("manifest.json", &"x".repeat(METADATA + 1));
    dir.set("Cargo.toml", "[package\nname='' ");
    dir.set("danger.csproj", r#"<!DOCTYPE Project [<!ENTITY x "trap.png">]><Project><ApplicationIcon>&x;</ApplicationIcon></Project>"#);
    dir.set("trap.png", "");
    dir.set("assets/icon.jpeg", "");
    dir.first("assets/icon.jpeg");
    assert_eq!(dir.scan().len(), 1);
}

#[test]
fn parallel_projects_do_not_share_same_named_manifest_results() {
    let handles: Vec<_> = (0..4)
        .map(|id| {
            std::thread::spawn(move || {
                let project = Tree::new();
                let icon = format!("app/src/main/res/mipmap/id{id}.png");
                project.set("app/src/main/AndroidManifest.xml", &format!(r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android"><application a:icon="@mipmap/id{id}"/></manifest>"#));
                project.set(&icon, "");
                project.first(&icon);
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
}
