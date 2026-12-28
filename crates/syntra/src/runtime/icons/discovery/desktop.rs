use super::*;
use toml_edit::{Document, Item};

pub(super) fn collect(s: &mut Search<'_>, root: &[PathBuf], modules: &[PathBuf]) {
    cargo(s);
    metadata(s, root, Path::new(""));
    for dir in ["assets", "data", "linux", "resources", "packaging", "src", "windows/runner", "Platforms/Windows"] {
        let path = Path::new(dir);
        if s.files.is_dir(path) {
            let entries = s.files.list(path);
            metadata(s, &entries, path);
        }
    }
    for dir in modules.iter().filter(|p| !matches!(name(p), "android" | "src" | "linux" | "data" | "packaging" | "windows")) {
        let entries = s.files.list(dir);
        metadata(s, &entries, dir);
    }
    flutter(s);
}

fn cargo(s: &mut Search<'_>) {
    let Some(text) = s.text(Path::new("Cargo.toml")) else { return };
    let Ok(doc) = Document::parse(&text) else { return };
    let item = doc.as_item();
    if let Some(pkg) = item.get("package") {
        crate_icons(s, Path::new(""), pkg);
    }
    let Some(workspace) = item.get("workspace") else { return };
    crate_icons(s, Path::new(""), workspace);
    let mut crates = BTreeSet::new();
    for key in ["default-members", "members"] {
        let Some(members) = workspace.get(key).and_then(Item::as_array) else { continue };
        for member in members.iter().filter_map(|m| m.as_str()).take(24) {
            let glob = member.strip_suffix("/*");
            let Some(path) = relative(Path::new(""), glob.unwrap_or(member)) else { continue };
            if path.ancestors().any(ignored) {
                continue;
            }
            if glob.is_some() {
                crates.extend(s.files.list(&path).into_iter().filter(|p| !ignored(p)).take(20));
            } else {
                crates.insert(path);
            }
        }
    }
    for dir in crates.into_iter().take(24) {
        let Some(content) = s.text(&dir.join("Cargo.toml")) else { continue };
        let Ok(member) = Document::parse(&content) else { continue };
        if let Some(pkg) = member.as_item().get("package").filter(|p| p.get("metadata").is_some() || member.as_item().get("bin").is_some() || s.files.exists(&dir.join("src/main.rs"))) {
            crate_icons(s, &dir, pkg);
            for folder in ["assets", "assets/icon", "assets/icons", "resources"] {
                s.asset_dir(&dir.join(folder), FALLBACK);
            }
        }
    }
}

fn crate_icons(s: &mut Search<'_>, dir: &Path, pkg: &Item) {
    if let Some(name) = pkg.get("name").and_then(Item::as_str) {
        s.names.insert(name.to_ascii_lowercase());
    }
    if let Some(meta) = pkg.get("metadata") {
        for scope in ["bundle", "winres", "windows"] {
            if let Some(value) = meta.get(scope).and_then(|v| v.get("icon")) {
                let values = value.as_array().into_iter().flat_map(|arr| arr.iter().filter_map(|item| item.as_str()));
                for value in value.as_str().into_iter().chain(values).take(16) {
                    s.explicit(dir, value, CONFIG);
                    if let Some(prefix) = value.strip_suffix(".icns") {
                        s.explicit(dir, prefix, CONFIG - 250);
                    }
                }
            }
        }
    }
    if let Some(source) = s.text(&dir.join("build.rs")) {
        for line in source.lines().map(str::trim).filter(|line| !line.starts_with("//")).take(2000) {
            if let Some((_, tail)) = line.split_once(".set_icon(") {
                if let Some((value, _)) = tail.trim_start().strip_prefix('"').and_then(|t| t.split_once('"')) {
                    s.explicit(dir, value, CONFIG - 50);
                }
            }
        }
    }
}

fn metadata(s: &mut Search<'_>, entries: &[PathBuf], dir: &Path) {
    for file in entries {
        let ext = extension(file).to_ascii_lowercase();
        match ext.as_str() {
            "csproj" | "vbproj" | "fsproj" | "wapproj" | "appxmanifest" | "vcxproj" | "props" => {
                let Some(content) = s.text(file) else { continue };
                let Some(doc) = xml(&content) else { continue };
                let root = doc.root_element();
                if !matches!(root.tag_name().name(), "Project" | "Package") {
                    continue;
                }
                for node in root.descendants().filter(|n| n.is_element()) {
                    match node.tag_name().name() {
                        "ApplicationIcon" => {
                            if let Some(value) = node.text() {
                                s.explicit(dir, value, CONFIG);
                            }
                        }
                        "MauiIcon" => {
                            if let Some(value) = node.attribute("Include") {
                                s.explicit(dir, value, CONFIG);
                            }
                        }
                        "Resource" | "Content" => {
                            if let Some(value) = node.attribute("Include").filter(|p| extension(Path::new(p)).eq_ignore_ascii_case("ico")) {
                                let Some(path) = relative(dir, value) else { continue };
                                let stem = path.file_stem().and_then(|v| v.to_str()).unwrap_or_default();
                                if matches!(stem.to_ascii_lowercase().as_str(), "app" | "appicon" | "icon" | "application") || file.file_stem().and_then(|v| v.to_str()).is_some_and(|v| v.eq_ignore_ascii_case(stem)) {
                                    s.add(path, LAUNCHER + 150);
                                }
                            }
                        }
                        "VisualElements" => {
                            for key in ["Square150x150Logo", "Square44x44Logo", "Logo"] {
                                if let Some(value) = node.attribute(key) {
                                    packaged(s, dir, value);
                                }
                            }
                        }
                        "Logo" if ext == "appxmanifest" => {
                            if let Some(value) = node.text() {
                                packaged(s, dir, value);
                            }
                        }
                        _ => {}
                    }
                }
                if ext != "props" {
                    for folder in ["Assets", "Resources", "Resources/AppIcon"] {
                        s.asset_dir(&dir.join(folder), FALLBACK);
                    }
                }
            }
            "rc" => {
                let Some(content) = s.text(file) else { continue };
                for line in content.lines() {
                    let Some((head, args)) = line.split_once('"') else { continue };
                    if !head.trim_start().starts_with(['/', '#']) && head.split_whitespace().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("ICON")) {
                        if let Some((icon, _)) = args.split_once('"') {
                            s.explicit(dir, icon, CONFIG);
                        }
                    }
                }
            }
            "desktop" => {
                let Some(content) = s.text(file) else { continue };
                let entry = content.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1).take_while(|line| !line.starts_with('['));
                if let Some(value) = entry.filter_map(|line| line.strip_prefix("Icon=")).next() {
                    if relative(dir, value).is_none() {
                        continue;
                    }
                    s.explicit(dir, value, CONFIG);
                    if !recognized(Path::new(value)) && !value.contains(['/', '\\']) {
                        s.names.insert(value.to_ascii_lowercase());
                        for path in ["icons/hicolor", "assets/icon/hicolor", "share/icons/hicolor", "data/icons/hicolor"] {
                            let path = Path::new(path);
                            if s.files.is_dir(path) {
                                for scale in ["scalable", "512x512", "256x256", "128x128", "64x64"] {
                                    let ext = if scale == "scalable" { "svg" } else { "png" };
                                    s.explicit(&path.join(scale).join("apps"), &format!("{value}.{ext}"), CONFIG - 100);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn packaged(s: &mut Search<'_>, dir: &Path, value: &str) {
    let Some(path) = relative(dir, value) else { return };
    s.add(path.clone(), CONFIG);
    let Some(stem) = path.file_stem().and_then(|st| st.to_str()) else { return };
    for suffix in ["scale-400", "scale-200", "scale-150", "scale-125", "scale-100", "targetsize-256"] {
        s.add(path.with_file_name(format!("{stem}.{suffix}.png")), CONFIG);
    }
}

fn flutter(s: &mut Search<'_>) {
    for file in ["pubspec.yaml", "flutter_launcher_icons.yaml", "flutter_icons.yaml"] {
        if let Some(text) = s.text(Path::new(file)) {
            yaml(&text, |section, key, value| {
                if matches!(section, "flutter_launcher_icons" | "flutter_icons") || section.is_empty() && file != "pubspec.yaml" {
                    let score = match key {
                        "image_path_android" => CONFIG + 120,
                        "image_path" => CONFIG,
                        "image_path_ios" => CONFIG - 160,
                        "adaptive_icon_foreground" => 5100,
                        _ => return,
                    };
                    s.explicit(Path::new(""), value, score);
                }
            });
        }
    }
    for root in ["ios/Runner/Assets.xcassets/AppIcon.appiconset", "macos/Runner/Assets.xcassets/AppIcon.appiconset"] {
        let dir = Path::new(root);
        let document = s.text(&dir.join("Contents.json")).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if let Some(images) = document.as_ref().and_then(|v| v.get("images")).and_then(|v| v.as_array()) {
            for path in images.iter().filter_map(|i| i.get("filename")?.as_str()).take(36) {
                s.explicit(dir, path, LAUNCHER + 100);
            }
        } else if s.files.is_dir(dir) {
            for path in s.files.list(dir).into_iter().filter(|path| extension(path) == "png").take(32) {
                s.add(path, LAUNCHER);
            }
        }
    }
    s.add("windows/runner/resources/app_icon.ico".into(), LAUNCHER);
}

pub(super) fn yaml(text: &str, mut visit: impl FnMut(&str, &str, &str)) {
    let mut section = "";
    for line in text.lines() {
        let content = line.trim();
        if content.starts_with('#') || content.is_empty() {
            continue;
        }
        let Some((key, value)) = content.split_once(':') else { continue };
        let key = key.trim().trim_matches(['\'', '"']);
        let value = value.trim();
        if line.starts_with(char::is_whitespace) {
            if section.is_empty() {
                continue;
            }
        } else {
            section = "";
            if value.is_empty() || value.starts_with('#') {
                section = key;
                continue;
            }
        }
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split_once(q).map(|(item, _)| item),
            Some(_) => Some(value.split(" #").next().unwrap_or_default().trim()),
            None => None,
        };
        if let Some(value) = value {
            visit(section, key, value);
        }
    }
}
