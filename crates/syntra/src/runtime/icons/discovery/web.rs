use super::*;
use serde_json::Value;

pub(super) fn collect(s: &mut Search<'_>, root: &[PathBuf]) {
    tauri(s);
    electron(s);
    let mut manifests = BTreeSet::new();
    for dir in ["", "public", "web", "static", "src", "app"] {
        let base = Path::new(dir);
        let files = if dir.is_empty() {
            root
        } else if s.files.is_dir(base) {
            &s.files.list(base)
        } else {
            continue;
        };
        if files.is_empty() && matches!(dir, "public" | "web") {
            s.explicit(base, "favicon", LAUNCHER);
        }
        for path in files {
            let file = name(path);
            match file {
                "index.html" | "index.htm" | "app.html" => {
                    if let Some(content) = s.text(path) {
                        html(s, base, &content, &mut manifests);
                    }
                }
                "manifest.json" | "site.webmanifest" | "manifest.webmanifest" => {
                    manifests.insert(path.to_owned());
                }
                "favicon.ico" | "favicon.svg" | "favicon.png" | "apple-touch-icon.png" | "apple-touch-icon-precomposed.png" | "android-chrome-512x512.png" | "android-chrome-192x192.png" => s.add(path.to_owned(), LAUNCHER),
                "icon.png" | "icon.svg" | "apple-icon.png" if matches!(dir, "public" | "app" | "web") => s.add(path.to_owned(), LAUNCHER - 50),
                _ if extension(path) == "webmanifest" => {
                    manifests.insert(path.to_owned());
                }
                _ => {}
            }
        }
        if matches!(dir, "web" | "public") {
            s.asset_dir(&base.join("icons"), FALLBACK);
        }
    }
    for path in manifests.into_iter().take(6) {
        let Some(data) = json(s, &path) else { continue };
        let Some(items) = data.get("icons").and_then(Value::as_array) else { continue };
        for item in items.iter().take(24) {
            let Some(url) = item.get("src").and_then(Value::as_str) else { continue };
            let purpose = item.get("purpose").and_then(Value::as_str).unwrap_or("any");
            let score = if purpose.split_ascii_whitespace().any(|v| v == "any") {
                CONFIG - 300
            } else if purpose.contains("maskable") {
                CONFIG - 400
            } else {
                FALLBACK
            };
            let dir = path.parent().unwrap_or(Path::new(""));
            for path in local_urls(dir, url) {
                s.add(path, score);
            }
        }
    }
}

fn local_urls(dir: &Path, url: &str) -> Vec<PathBuf> {
    let url = url.trim().split(['?', '#']).next().unwrap_or_default();
    let url = url.strip_prefix("%PUBLIC_URL%/").unwrap_or(url);
    if url.starts_with("//") || url.contains(['\\', '%']) {
        return vec![];
    }
    let rooted = url.starts_with('/');
    let url = url.trim_start_matches('/');
    let top = dir.iter().next().map(PathBuf::from).unwrap_or_default();
    let base = if rooted { &top } else { dir };
    let mut paths = Vec::new();
    if let Some(path) = relative(base, url) {
        paths.push(path);
    }
    if dir.as_os_str().is_empty() {
        if let Some(path) = relative(Path::new("public"), url) {
            paths.push(path);
        }
    }
    paths
}

fn html(s: &mut Search<'_>, dir: &Path, content: &str, manifests: &mut BTreeSet<PathBuf>) {
    let lower = content.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some((_, tail)) = rest.split_once('<') {
        if tail.starts_with("!--") {
            rest = tail.split_once("-->").map_or("", |(_, end)| end);
            continue;
        }
        if let Some(tag) = ["script", "style", "template"].into_iter().find(|t| tail.starts_with(t)) {
            rest = tail.split_once(&format!("</{tag}>")).map_or("", |(_, end)| end);
            continue;
        }
        if tail.starts_with("body") || tail.starts_with("/head") {
            break;
        }
        let Some((tag, end)) = tail.split_once('>') else { break };
        rest = end;
        if !tag.starts_with("link") || !tag[4..].starts_with(char::is_whitespace) {
            continue;
        }
        let start = lower.len() - tail.len();
        let original = &content[start + 4..start + tag.len()];
        let mut attrs = original.trim_start();
        let mut rel = "";
        let mut href = "";
        while !attrs.is_empty() {
            let at = attrs.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(attrs.len());
            let key = &attrs[..at];
            attrs = attrs[at..].trim_start();
            let Some(value) = attrs.strip_prefix('=').map(str::trim_start) else { continue };
            let value = if let Some(q @ ('"' | '\'')) = value.chars().next() {
                let Some((item, tail)) = value[1..].split_once(q) else { break };
                attrs = tail.trim_start();
                item
            } else {
                let at = value.find(char::is_whitespace).unwrap_or(value.len());
                attrs = value[at..].trim_start();
                &value[..at]
            };
            if key.eq_ignore_ascii_case("rel") {
                rel = value;
            }
            if key.eq_ignore_ascii_case("href") {
                href = value;
            }
        }
        for path in local_urls(dir, href) {
            let rel = rel.to_ascii_lowercase();
            if rel.split_ascii_whitespace().any(|word| matches!(word, "icon" | "apple-touch-icon" | "apple-touch-icon-precomposed")) {
                s.add(path, CONFIG - 450);
            } else if rel == "manifest" && (extension(&path) == "webmanifest" || extension(&path) == "json" && name(&path).to_ascii_lowercase().contains("manifest")) {
                manifests.insert(path);
            }
        }
    }
}

fn json(s: &mut Search<'_>, path: &Path) -> Option<Value> {
    serde_json::from_str(&s.text(path)?).ok()
}

fn icons(s: &mut Search<'_>, dir: &Path, item: &Value) {
    if let Some(icon) = item.as_str() {
        s.explicit(dir, icon, CONFIG);
    }
    if let Some(icons) = item.as_array() {
        for value in icons.iter().take(24).filter_map(Value::as_str) {
            s.explicit(dir, value, CONFIG);
        }
    }
}

fn tauri(s: &mut Search<'_>) {
    for base in ["src-tauri", ""] {
        let dir = Path::new(base);
        let mut tauri = false;
        for config in ["tauri.conf.json", "tauri.windows.conf.json", "tauri.linux.conf.json"] {
            if let Some(data) = json(s, &dir.join(config)) {
                tauri = true;
                for location in ["/bundle/icon", "/tauri/bundle/icon"] {
                    if let Some(item) = data.pointer(location) {
                        icons(s, dir, item);
                    }
                }
            }
        }
        if tauri || !base.is_empty() {
            s.asset_dir(&dir.join("icons"), LAUNCHER + 150);
        }
    }
}

fn builder(s: &mut Search<'_>, data: &Value) {
    for path in ["/icon", "/win/icon", "/linux/icon", "/mac/icon", "/packagerConfig/icon"] {
        if let Some(item) = data.pointer(path) {
            icons(s, Path::new(""), item);
            if let Some(icon) = item.as_str() {
                let base = data.pointer("/directories/buildResources").and_then(Value::as_str).unwrap_or("build");
                if let Some(dir) = relative(Path::new(""), base) {
                    s.explicit(&dir, icon, CONFIG - 200);
                }
            }
        }
    }
}

fn electron(s: &mut Search<'_>) {
    let mut app = false;
    if let Some(package) = json(s, Path::new("package.json")) {
        for key in ["name", "productName"] {
            if let Some(name) = package.get(key).and_then(Value::as_str) {
                s.names.insert(name.to_ascii_lowercase());
            }
        }
        for key in ["/build", "/config/forge"] {
            if let Some(section) = package.pointer(key) {
                app = true;
                builder(s, section);
            }
        }
        app |= ["/devDependencies/electron", "/dependencies/electron", "/devDependencies/electron-builder"].iter().any(|key| package.pointer(key).is_some());
    }
    for path in ["electron-builder.json", "forge.config.json"] {
        if let Some(data) = json(s, Path::new(path)) {
            app = true;
            builder(s, &data);
        }
    }
    for path in ["electron-builder.yaml", "electron-builder.yml"] {
        if let Some(content) = s.text(Path::new(path)) {
            app = true;
            desktop::yaml(&content, |section, key, value| {
                if matches!(section, "" | "win" | "mac" | "linux") && key == "icon" {
                    s.explicit(Path::new(""), value, CONFIG);
                    s.explicit(Path::new("build"), value, CONFIG - 200);
                }
            });
        }
    }
    for file in ["forge.config.js", "forge.config.ts", "forge.config.cjs", "electron-builder.js", "electron-builder.cjs"] {
        if let Some(contents) = s.text(Path::new(file)) {
            app = true;
            let block = if file.starts_with("forge") { contents.split_once("packagerConfig").and_then(|(_, part)| part.split_once('{')).and_then(|(_, part)| part.split_once('}')).map_or("", |(config, _)| config) } else { &contents };
            for part in block.lines().map(str::trim).filter(|line| !line.starts_with(['/', '*'])).flat_map(|line| line.split([',', '{'])) {
                let Some((key, value)) = part.split_once(':') else { continue };
                if key.trim().trim_matches(['\'', '"']) != "icon" {
                    continue;
                }
                let value = value.trim();
                if let Some(q @ ('"' | '\'')) = value.chars().next() {
                    if let Some((path, _)) = value[1..].split_once(q) {
                        s.explicit(Path::new(""), path, CONFIG);
                    }
                }
            }
        }
    }
    if app {
        s.explicit(Path::new(""), "build/icon", LAUNCHER);
        s.asset_dir(Path::new("build/icons"), LAUNCHER);
        s.asset_dir(Path::new("resources"), LAUNCHER);
    }
}
