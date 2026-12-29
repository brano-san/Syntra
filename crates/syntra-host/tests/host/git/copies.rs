use super::*;
use syntra_core::command::Utility;
use syntra_core::git::{Worktree, BRANCH_EXISTS, COPY_CANCELLED};
use syntra_host::proto::{HostError, HostErrorKind, ToHost};

struct Repo {
    sandbox: Temp,
    root: PathBuf,
    host: HostHandle,
    rx: Receiver<HostEvent>,
}

impl Repo {
    fn new(name: &str) -> Self {
        let sandbox = Temp::new(name);
        let root = sandbox.0.join("main");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        for i in 0..8 {
            fs::write(root.join(format!("file-{i}.txt")), format!("line one of {i}\nline two of {i}\n")).unwrap();
        }
        fs::write(root.join(".gitignore"), "build/\n").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "--quiet", "-m", "base"]);
        let (host, rx) = start(true);
        Self { sandbox, root, host, rx }
    }

    fn run(&self, operation: Utility) -> Result<String, HostError> {
        match reply(&self.rx, self.host.request(Request::Utility { cwd: self.root.to_str().unwrap().into(), operation }))? {
            Reply::Text { text, .. } => Ok(text.to_string()),
            other => panic!("{other:?}"),
        }
    }

    fn query(&self, query: GitQuery) -> Result<Reply, HostError> {
        reply(&self.rx, self.host.request(Request::ReadGit { cwd: self.root.to_str().unwrap().into(), query }))
    }

    fn trees(&self) -> Vec<Worktree> {
        let Reply::GitData(GitData::Worktrees(trees)) = self.query(GitQuery::Worktrees).unwrap() else { panic!() };
        trees
    }

    fn tree(&self, folder: &str) -> Worktree {
        self.trees().into_iter().find(|tree| Path::new(&tree.path).file_name().unwrap() == folder).unwrap()
    }

    fn branches(&self) -> String {
        let output = Command::new("git").current_dir(&self.root).args(["for-each-ref", "--format=%(refname:short)", "refs/heads"]).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().replace('\n', " ")
    }

    fn refuse(&self, folder: &str, reason: &str) {
        let error = self.run(Utility::RemoveWorktree(self.tree(folder))).unwrap_err();
        assert_eq!(error.message, reason);
        assert!(self.sandbox.0.join(folder).join(".git").is_file());
    }

    fn interrupt(&self, folder: &str) {
        let marker = self.root.join(".git/worktrees").join(folder);
        fs::write(marker.join("locked"), "initializing").unwrap();
        fs::remove_file(marker.join("index")).unwrap();
        let copy = self.sandbox.0.join(folder);
        fs::remove_file(copy.join("file-7.txt")).unwrap();
        fs::write(copy.join("file-6.txt"), "line one").unwrap();
        fs::write(copy.join("file-5.txt"), "").unwrap();
    }
}

#[test]
fn an_unfinished_copy_is_reported_and_never_accepted_while_a_user_lock_is() {
    let repo = Repo::new("unfinished");
    repo.run(Utility::Worktree("good".into())).unwrap();
    repo.run(Utility::Worktree("part".into())).unwrap();
    git(&repo.root, &["worktree", "lock", "--reason", "initializing the demo", "../main-good"]);
    repo.interrupt("main-part");
    let good = repo.tree("main-good");
    assert!(!good.incomplete && !good.main);
    assert_eq!(repo.query(GitQuery::VerifyWorktree(good.clone())).unwrap(), Reply::GitData(GitData::Verified(good)));
    let part = repo.tree("main-part");
    assert!(part.incomplete);
    assert_eq!(repo.query(GitQuery::VerifyWorktree(part.clone())).unwrap_err().message, "Git worktree incomplete");
    let hidden = Worktree { incomplete: false, ..part };
    assert!(repo.query(GitQuery::VerifyWorktree(hidden)).is_err());
    assert!(repo.tree("main").main);
    repo.refuse("main-good", "Git worktree locked");
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn an_unfinished_copy_is_removed_only_while_it_holds_nothing_but_git_files() {
    let repo = Repo::new("remove-unfinished");
    repo.run(Utility::WorktreeBranch("topic/one".into())).unwrap();
    let folder = "main-topic-one";
    let copy = repo.sandbox.0.join(folder);
    repo.interrupt(folder);
    for (name, text) in [("notes.txt", "mine"), ("build/output.txt", "ignored"), ("file-1.txt", "changed by hand")] {
        let path = copy.join(name);
        let before = fs::read(&path).ok();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        repo.refuse(folder, "Git worktree has changes");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        match before {
            Some(bytes) => fs::write(&path, bytes).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        let _ = fs::remove_dir(copy.join("build"));
    }
    repo.run(Utility::RemoveWorktree(repo.tree(folder))).unwrap();
    assert!(!copy.exists());
    assert_eq!(repo.trees().len(), 1);
    assert_eq!(repo.branches(), "main topic/one");
    assert_eq!(fs::read_dir(repo.root.join(".git/worktrees")).map_or(0, Iterator::count), 0);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn cancelling_a_slow_checkout_leaves_no_folder_and_no_branch() {
    let repo = Repo::new("cancel");
    fs::write(repo.root.join(".gitattributes"), "*.txt filter=slow\n").unwrap();
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "filter"]);
    git(&repo.root, &["config", "filter.slow.smudge", "sleep 1; cat"]);
    git(&repo.root, &["config", "filter.slow.clean", "cat"]);
    let copy = repo.sandbox.0.join("main-slow");
    let id = repo.host.request(Request::Utility { cwd: repo.root.to_str().unwrap().into(), operation: Utility::WorktreeBranch("slow".into()) });
    let deadline = std::time::Instant::now() + WAIT;
    while !copy.join("file-1.txt").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(repo.host.send(ToHost::Cancel { id }));
    let error = reply(&repo.rx, id).unwrap_err();
    assert_eq!((error.kind, error.to_string().as_str()), (HostErrorKind::Cancelled, COPY_CANCELLED));
    assert!(!copy.exists());
    assert_eq!(repo.trees().len(), 1);
    assert_eq!(repo.branches(), "main");
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_copy_gets_its_own_branch_and_name_conflicts_are_explained() {
    let repo = Repo::new("branch");
    let path = repo.run(Utility::WorktreeBranch("feature/one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-feature-one");
    assert_eq!(Path::new(&path).canonicalize().unwrap(), copy.canonicalize().unwrap());
    assert_eq!(repo.tree("main-feature-one").branch.as_deref(), Some("feature/one"));
    fs::write(copy.join("file-0.txt"), "copy\n").unwrap();
    fs::write(repo.root.join("file-0.txt"), "original\n").unwrap();
    assert_eq!(fs::read_to_string(copy.join("file-0.txt")).unwrap(), "copy\n");
    git(&repo.root, &["branch", "taken"]);
    for name in ["taken", "feature", "taken/deeper"] {
        let error = repo.run(Utility::WorktreeBranch(name.into())).unwrap_err();
        assert_eq!(error.to_string(), BRANCH_EXISTS, "{name}");
    }
    for name in ["", "-b", "a..b", "a//b", "a/", "/a", "a.lock", ".a", "a b", "HEAD", "a:b", "a\\b"] {
        assert_eq!(repo.run(Utility::WorktreeBranch(name.into())).unwrap_err().message, "invalid branch name", "{name}");
    }
    assert_eq!(repo.branches(), "feature/one main taken");
    assert_eq!(fs::read_dir(&repo.sandbox.0).unwrap().count(), 2);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn removal_refuses_every_kind_of_unsaved_work_and_keeps_the_branch() {
    let repo = Repo::new("retire");
    repo.run(Utility::WorktreeBranch("topic".into())).unwrap();
    let folder = "main-topic";
    let copy = repo.sandbox.0.join(folder);
    git(&repo.root, &["config", "status.showUntrackedFiles", "no"]);
    fs::write(copy.join("notes.txt"), "new").unwrap();
    repo.refuse(folder, "Git worktree has changes");
    git(&copy, &["add", "notes.txt"]);
    repo.refuse(folder, "Git worktree has changes");
    let stale = repo.tree(folder);
    git(&copy, &["commit", "--quiet", "-m", "local work"]);
    assert_eq!(repo.run(Utility::RemoveWorktree(stale)).unwrap_err().message, "invalid or changed Git selection");
    repo.refuse(folder, "Git worktree has unpublished commits");
    git(&copy, &["checkout", "--quiet", "--detach"]);
    git(&repo.root, &["branch", "-D", "topic"]);
    repo.refuse(folder, "Git worktree has unpublished commits");
    git(&copy, &["checkout", "--quiet", "-b", "topic"]);
    git(&repo.root, &["merge", "--quiet", "--ff-only", "topic"]);
    fs::write(copy.join("file-2.txt"), "edited").unwrap();
    repo.refuse(folder, "Git worktree has changes");
    git(&copy, &["checkout", "--", "file-2.txt"]);
    fs::create_dir(copy.join("build")).unwrap();
    fs::write(copy.join("build/output"), "ignored").unwrap();
    let main = repo.tree("main");
    assert_eq!(repo.run(Utility::RemoveWorktree(main)).unwrap_err().message, "Git main worktree");
    repo.run(Utility::RemoveWorktree(repo.tree(folder))).unwrap();
    assert!(!copy.exists());
    assert_eq!(repo.branches(), "main topic");
    assert!(repo.root.join("notes.txt").is_file());
    shutdown(&repo.host, &repo.rx);
}
