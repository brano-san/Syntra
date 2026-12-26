#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

#[test]
fn nested_ignore_fuzzy_refresh_and_limits() {
    let dir = std::env::temp_dir().join(format!("melro-index-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir_all(&dir).unwrap();
    for path in [
        "src/Мой проект.rs",
        "src/book/a1.rs",
        "src/a2.rs",
        "src/a3.rs",
        "src/keep.tmp",
        "src/deep/drop.tmp",
        "src/ignore.txt",
        "src/deep/ignore.txt",
        "target/f.rs",
        "node_modules/f.rs",
        ".git/config",
        "lib/target/file",
        "tmp folder/build.txt",
        "test#name",
        "!input",
        "z/foo.rs",
    ] {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::write(dir.join(".gitignore"), "*.tmp\n/src/**/a[1-2].rs\ntmp folder/\n\\!input\n# comment\n").unwrap();
    fs::write(dir.join("src/.gitignore"), "!keep.tmp\n/ignore.t?t\n").unwrap();
    let cache = Cache::default();
    let stop = AtomicBool::new(false);
    let search = |q: &str, refresh| cache.search(dir.to_str().unwrap().into(), q.into(), refresh, &stop);
    let paths = |query: &str, refresh| {
        let Reply::FileSuggestions { paths, truncated: false } = search(query, refresh).unwrap() else { panic!() };
        paths
    };
    assert_eq!(paths("", true), [".gitignore", "src/.gitignore", "src/a3.rs", "src/deep/ignore.txt", "src/keep.tmp", "src/Мой проект.rs", "test#name", "z/foo.rs"]);
    assert_eq!(paths("МПР", false), ["src/Мой проект.rs"]);
    assert_eq!(paths("src/", false).len(), 5);
    fs::write(dir.join("new"), "").unwrap();
    assert!(paths("new", false).is_empty());
    assert_eq!(paths("new", true), ["new"]);
    for i in 0..MAX_RESULTS {
        fs::write(dir.join(format!("{i}")), "").unwrap();
    }
    assert!(matches!(search("",true),Ok(Reply::FileSuggestions{paths,truncated:true}) if paths.len()==MAX_RESULTS));
    stop.store(true, Ordering::Release);
    assert_eq!(search("", false).unwrap_err().kind, HostErrorKind::Cancelled);
    fs::remove_dir_all(&dir).unwrap();
    stop.store(false, Ordering::Release);
    assert!(search("", true).is_err());
    assert!(search("", false).is_err());
    assert!(cache.search(r"\\wsl$\test".to_owned(), String::new(), true, &stop).is_err());
}
