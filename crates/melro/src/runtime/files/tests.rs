use super::*;

#[test]
fn wsl_folder_reaches_only_the_requested_host() {
    let root = TargetPath { target: Target::wsl("guid", "Ubuntu", "dev"), path: "/home/dev/Проект".into() };
    let result = suggest(17, root.clone(), "rs".into(), true, |target, request| {
        assert_eq!(target, &root.target);
        assert_eq!(request, Request::FileSuggestions { root: root.path.to_string(), query: "rs".into(), refresh: true });
        Ok(Reply::FileSuggestions { paths: vec!["src/Мой проект.rs".into()], truncated: false })
    });
    assert!(matches!(result, Ok(Update::FileSuggestions { request: 17, paths: Some(_), truncated: false })));
    let result = suggest(18, root.clone(), String::new(), false, |target, _| {
        assert_eq!(target, &root.target);
        Err(Error::Closed)
    });
    assert!(matches!(result, Err(Error::Closed)));
    for path in ["../secret", "/outside", "bad\nname", r"\\wsl$\Ubuntu\file"] {
        let result = suggest(19, root.clone(), String::new(), false, |_, _| Ok(Reply::FileSuggestions { paths: vec![path.into()], truncated: false }));
        assert!(matches!(result, Err(Error::InvalidData)));
    }
    let unc = TargetPath { target: Target::Local, path: r"\\wsl.localhost\Ubuntu\project".into() };
    assert!(matches!(suggest(20, unc, String::new(), true, |_, _| Err(Error::Closed)), Err(Error::InvalidData)));
}
