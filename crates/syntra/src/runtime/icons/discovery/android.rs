use super::*;
use super::super::android::candidates as resolve;

const NS: &str = "http://schemas.android.com/apk/res/android";
const FOREGROUND: &str = "@drawable/ic_launcher_foreground";
const BACKGROUND: &str = "@drawable/ic_launcher_background";
const COLOR: &str = "@color/ic_launcher_background";

#[derive(Default)]
struct Application {
    icon: String,
    round: String,
    launcher: bool,
}

fn manifest(content: &str) -> Option<Application> {
    let doc = xml(content)?;
    let root = doc.root_element();
    if !root.has_tag_name("manifest") {
        return None;
    }
    let app = root.children().find(|n| n.has_tag_name("application"))?;
    let launcher = app.descendants().any(|n| n.has_tag_name("category") && n.attribute((NS, "name")) == Some("android.intent.category.LAUNCHER"));
    let icon = |key| app.attribute((NS, key)).filter(|s| s.len() <= 256 && s.starts_with('@')).unwrap_or_default().to_owned();
    Some(Application { icon: icon("icon"), round: icon("roundIcon"), launcher })
}

pub(super) fn collect(search: &mut Search<'_>, modules: &[PathBuf]) {
    let mut roots = vec!["app/src/main".into(), "android/app/src/main".into(), "src/main".into()];
    roots.extend(modules.iter().map(|dir| dir.join("src/main")));
    if search.files.exists(Path::new("AndroidManifest.xml")) {
        roots.push(PathBuf::new());
    }
    let mut seen = BTreeSet::new();
    let mut applications = vec![];
    for main in roots {
        if !seen.insert(main.clone()) || !search.files.is_dir(&main.join("res")) {
            continue;
        }
        let app = search.text(&main.join("AndroidManifest.xml")).as_deref().and_then(manifest);
        let conventional = matches!(main.to_str(), Some("app/src/main" | "src/main" | "android/app/src/main" | ""));
        if !conventional && app.is_none() {
            continue;
        }
        let app = app.unwrap_or_default();
        let rank = if app.launcher { 220 } else { 0 } + if conventional { 120 } else { 0 };
        applications.push((rank, main.join("res"), app));
    }
    applications.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
    for (rank, res, app) in applications.into_iter().take(6) {
        resources(search, &res, rank, app);
    }
}

fn resources(search: &mut Search<'_>, res: &Path, rank: u32, app: Application) {
    let mut queries = vec![("@mipmap/ic_launcher", 7000), ("@drawable/ic_launcher", 7000), ("@mipmap/ic_launcher_round", 6800), ("@mipmap/launcher_icon", 6700), (FOREGROUND, 5100), ("@mipmap/ic_launcher_foreground", 5100), (BACKGROUND, 0), (COLOR, 0)];
    if !app.icon.is_empty() {
        queries.insert(0, (&app.icon, 9300));
    }
    if !app.round.is_empty() {
        queries.push((&app.round, 7600));
    }
    let refs = queries.iter().map(|(key, _)| *key).collect::<Vec<_>>();
    let mut foreground = None;
    let mut background = None;
    let mut adaptive = false;
    for ((key, score), (paths, resolved)) in queries.into_iter().zip(resolve(search.files, res, &refs)) {
        if score == 0 {
            if resolved {
                background.get_or_insert(key);
            }
            continue;
        }
        if score == 5100 && !paths.is_empty() {
            foreground.get_or_insert(key);
        }
        for (i, path) in paths.into_iter().take(5).enumerate() {
            let resource = if (6700..=7000).contains(&score) && is_adaptive(search, &path) {
                adaptive = true;
                8200
            } else {
                score
            };
            search.add(path, resource + rank - (i as u32 * 4));
        }
    }
    if let (Some(front), Some(back)) = (foreground, background) {
        search.ranked.insert(res.to_owned(), (6100 + rank, Some((front.to_owned(), back.to_owned()))));
    }
    if !adaptive && app.icon.is_empty() {
        for folder in ["mipmap-anydpi-v26", "mipmap-anydpi", "mipmap"] {
            for path in search.files.list(&res.join(folder)).into_iter().filter(|p| extension(p) == "xml").take(6) {
                if is_adaptive(search, &path) {
                    search.add(path, 8100 + rank);
                }
            }
        }
    }
}

fn is_adaptive(search: &mut Search<'_>, path: &Path) -> bool {
    extension(path) == "xml" && search.text(path).as_deref().and_then(xml).is_some_and(|doc| doc.root_element().has_tag_name("adaptive-icon"))
}
