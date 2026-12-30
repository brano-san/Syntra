use super::*;
use syntra_core::git::{AgentEdit, EditAction, EditDecision, EditResult, EditVersion};

const OLD: &str = "alpha\nbeta\n";
const NEW: &str = "alpha\ngamma\n";

struct Fixture {
    _temp: Temp,
    root: PathBuf,
    file: PathBuf,
    probe: Probe,
    edit: AgentEdit,
}

impl Fixture {
    fn new() -> Self {
        let temp = Temp::new(&format!("edit-{:?}", std::thread::current().id()));
        let root = temp.0.join("main");
        fs::create_dir_all(root.join("src")).unwrap();
        let file = root.join("src/sample.txt");
        fs::write(&file, OLD).unwrap();
        fs::write(root.join("manual"), "original\n").unwrap();
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);
        fs::write(root.join("manual"), "keep me\n").unwrap();
        git(&root, &["add", "manual"]);
        let probe = Probe::new();
        let (_, stats) = probe.result(&root, None, true);
        let edit = AgentEdit { worktree: stats.worktree, head: stats.baseline.unwrap(), dirty: stats.files.into_iter().map(|f| f.path).collect(), path: "src/sample.txt".into(), other_paths: vec![], patches: vec!["@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n".into()] };
        fs::write(&file, NEW).unwrap();
        Self { _temp: temp, root, file, probe, edit }
    }
    fn request(&self, action: EditAction) -> EditResult {
        let request = Request::ReviewEdit { cwd: self.root.to_str().unwrap().into(), edit: Box::new(self.edit.clone()), action };
        let Reply::GitData(GitData::Edit(result)) = reply(&self.probe.rx, self.probe.host.request(request)).unwrap() else { panic!() };
        *result
    }
    fn preview(&self) -> EditVersion {
        let result = self.request(EditAction::Preview);
        let EditResult::Preview { version, lines } = result else { panic!("{result:?}") };
        assert_eq!(lines, ["@@ -1,2 +1,2 @@", " alpha", "-beta", "+gamma"]);
        version
    }
}

#[cfg(windows)]
#[test]
fn edit_review_matches_canonical_git_root_to_windows_directory_spelling() {
    let mut f = Fixture::new();
    f.root.set_file_name("MAIN");
    assert_eq!(f.root.canonicalize().unwrap(), f.file.parent().unwrap().parent().unwrap().canonicalize().unwrap());
    f.preview();
    f.edit.path = f.root.join("src/sample.txt").to_str().unwrap().into();
    let version = f.preview();
    assert_eq!(f.request(EditAction::Decide(EditDecision::Reject, Box::new(version))), EditResult::Decided(EditDecision::Reject));
    assert_eq!(fs::read_to_string(&f.file).unwrap(), OLD);
}

#[test]
fn edit_review_restores_crlf_from_lf_blob_and_rejects_mixed_endings() {
    let f = Fixture::new();
    git(&f.root, &["config", "core.autocrlf", "true"]);
    fs::write(&f.file, NEW.replace('\n', "\r\n")).unwrap();
    let version = f.preview();
    assert_eq!(f.request(EditAction::Decide(EditDecision::Reject, Box::new(version))), EditResult::Decided(EditDecision::Reject));
    assert_eq!(fs::read(&f.file).unwrap(), OLD.replace('\n', "\r\n").as_bytes());
    git(&f.root, &["diff", "--exit-code", "--", "src/sample.txt"]);
    fs::write(&f.file, "alpha\ngamma\r\n").unwrap();
    assert_eq!(f.request(EditAction::Preview), EditResult::Conflict);
}

#[test]
fn edit_review_never_restores_lf_after_erasing_a_crlf_file() {
    let mut f = Fixture::new();
    git(&f.root, &["config", "core.autocrlf", "true"]);
    git(&f.root, &["checkout", "--", "src/sample.txt"]);
    assert_eq!(fs::read(&f.file).unwrap(), OLD.replace('\n', "\r\n").as_bytes());
    fs::write(&f.file, "").unwrap();
    f.edit.patches = vec!["@@ -1,2 +0,0 @@\n-alpha\n-beta\n".into()];
    assert_eq!(f.request(EditAction::Preview), EditResult::Conflict);
    assert!(fs::read(&f.file).unwrap().is_empty());
}

#[test]
fn edit_decisions_preserve_the_index_and_every_other_file() {
    let mut f = Fixture::new();
    let index = fs::read(f.root.join(".git/index")).unwrap();
    let v = f.preview();
    assert_eq!(f.request(EditAction::Decide(EditDecision::Accept, Box::new(v))), EditResult::Decided(EditDecision::Accept));
    assert_eq!(fs::read_to_string(&f.file).unwrap(), NEW);
    f.edit.path = f.file.to_str().unwrap().into();
    let v = f.preview();
    assert_eq!(f.request(EditAction::Decide(EditDecision::Reject, Box::new(v))), EditResult::Decided(EditDecision::Reject));
    assert_eq!(fs::read_to_string(&f.file).unwrap(), OLD);
    assert_eq!(fs::read_to_string(f.root.join("manual")).unwrap(), "keep me\n");
    assert_eq!(fs::read(f.root.join(".git/index")).unwrap(), index);
}

#[test]
fn edit_review_conflicts_with_other_edits_staged_changes_replacements_and_new_head() {
    let mut f = Fixture::new();
    let v = f.preview();
    let reject = EditAction::Decide(EditDecision::Reject, Box::new(v));
    f.edit.dirty.push(f.edit.path.clone());
    assert_eq!(f.request(EditAction::Preview), EditResult::Conflict);
    f.edit.dirty.pop();
    f.edit.other_paths.push(f.file.to_str().unwrap().into());
    assert_eq!(f.request(EditAction::Preview), EditResult::Conflict);
    f.edit.other_paths.clear();
    fs::write(&f.file, "manual\ngamma\n").unwrap();
    assert_eq!(f.request(reject.clone()), EditResult::Conflict);
    assert_eq!(fs::read_to_string(&f.file).unwrap(), "manual\ngamma\n");
    fs::rename(&f.file, f.root.join("saved")).unwrap();
    fs::write(&f.file, NEW).unwrap();
    assert_eq!(f.request(reject), EditResult::Conflict);
    let v = f.preview();
    let reject = EditAction::Decide(EditDecision::Reject, Box::new(v));
    git(&f.root, &["add", "src/sample.txt"]);
    assert_eq!(f.request(reject.clone()), EditResult::Conflict);
    git(&f.root, &["commit", "-m", "new", "--", "manual"]);
    assert_eq!(f.request(reject), EditResult::Conflict);
    assert_eq!(fs::read_to_string(&f.file).unwrap(), NEW);
}

#[test]
fn edit_review_refuses_aliases_traversal_and_competing_writers() {
    let mut f = Fixture::new();
    let v = f.preview();
    let reject = EditAction::Decide(EditDecision::Reject, Box::new(v));
    let writer = fs::OpenOptions::new().write(true).open(&f.file).unwrap();
    assert!(!matches!(f.request(reject.clone()), EditResult::Decided(_)));
    drop(writer);
    fs::hard_link(&f.file, f.root.join("alias")).unwrap();
    assert!(!matches!(f.request(reject.clone()), EditResult::Decided(_)));
    assert_eq!(fs::read_to_string(f.root.join("alias")).unwrap(), NEW);
    for path in ["src/../src/sample.txt", "../src/sample.txt", ".git/config", "C:src/sample.txt", "src/sample.txt:stream", ".env"] {
        f.edit.path = path.into();
        assert!(!matches!(f.request(reject.clone()), EditResult::Decided(_)));
    }
    #[cfg(unix)]
    {
        fs::rename(f.root.join("src"), f.root.join("previous")).unwrap();
        fs::remove_file(f.root.join("alias")).unwrap();
        std::os::unix::fs::symlink("previous", f.root.join("src")).unwrap();
        f.edit.path = "src/sample.txt".into();
        assert!(!matches!(f.request(reject), EditResult::Decided(_)));
    }
    assert_eq!(fs::read_to_string(&f.file).unwrap(), NEW);
}
