#![allow(clippy::unwrap_used)]
use super::*;
use syntra_host::proto::HostErrorKind;

#[test]
fn ollama_host_wait_covers_the_operation_and_inventory_refresh() {
    use syntra_core::opencode::Task;
    for task in [Task::Load("local".into(), None), Task::Keep("local".into(), Some(5)), Task::Pull("local".into()), Task::Unload("local".into()), Task::Remove("local".into(), "digest".into())] {
        let operation = task.operation_timeout();
        let wait = Hosts::request_timeout(&Request::LocalModels { port: 11434, task });
        assert!(operation > REPLY_WAIT);
        assert!(wait >= operation + REPLY_WAIT);
    }
}

#[test]
fn installer_events_never_replace_the_final_reply_or_leak_into_other_requests() {
    let replies = Requests::default();
    let id = RequestId(7);
    let other = replies.expect(RequestId(3));
    replies.complete(id, Ok(Reply::InstallProgress(InstallProgress::Started)));
    let rx = replies.register(id, true);
    for _ in 0..50 {
        replies.complete(id, Ok(Reply::InstallProgress(InstallProgress::Downloading)));
    }
    replies.complete(id, Ok(Reply::InstallFailed(syntra_core::maintenance::InstallError::TimedOut)));
    let results: Vec<_> = rx.try_iter().collect();
    assert_eq!(results.len(), InstallProgress::LIMIT + 1);
    assert_eq!(results[0], Ok(Reply::InstallProgress(InstallProgress::Started)));
    assert!(matches!(results.last(), Some(Ok(Reply::InstallFailed(_)))));
    assert!(other.is_empty());
}

#[test]
fn loss_before_registration_preserves_early_reply_and_resolves_waiters() {
    let replies = Requests::default();
    let pending = replies.expect(RequestId(1));
    replies.complete(RequestId(2), Ok(Reply::Written { path: "file".into() }));
    replies.close();
    for reply in [pending, replies.expect(RequestId(3))] {
        assert!(matches!(reply.try_recv(), Ok(Err(HostError { kind: HostErrorKind::OutcomeUnknown, .. }))));
    }
    assert!(matches!(replies.expect(RequestId(2)).try_recv(), Ok(Ok(Reply::Written { .. }))));
    assert!(held(&replies.0).waiting.is_empty());
}

#[cfg(windows)]
#[test]
fn local_ready_publishes_handle_before_use_and_shutdown_releases_it() {
    let (tx, rx) = bounded(2);
    let mut hosts = Hosts::new(tx);
    let generation = ConnectionId::fresh();
    hosts.connect(Target::Local, generation).unwrap();
    assert!(matches!(rx.recv_timeout(Duration::from_secs(3)), Ok(HostEvent::Ready { .. })));
    hosts.activate(generation);
    let (handle, _) = hosts.reach(&Target::Local).unwrap();
    assert_eq!(held(&hosts.0.links)[&generation].handle.as_ref().unwrap().generation(), handle.generation());
    hosts.send(HostCommand::Shutdown { generation, deadline: Instant::now() + Duration::from_secs(1) }).unwrap();
    assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(HostEvent::Drained { .. })));
    assert!(held(&hosts.0.links).is_empty());
}

#[cfg(windows)]
#[test]
fn cancelled_copy_reports_what_stays_on_disk_and_deletes_nothing() {
    use syntra_core::command::Utility;
    let dir = std::env::temp_dir().join(NativeId::unique().as_str());
    let root = dir.join("main");
    std::fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let identity = ["-c", "core.hooksPath=/dev/null", "-c", "user.name=Syntra", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"];
        assert!(std::process::Command::new("git").current_dir(&root).args(identity).args(args).output().unwrap().status.success());
    };
    git(&["init", "--quiet"]);
    for i in 0..20 {
        std::fs::write(root.join(format!("{i}.txt")), "text").unwrap();
    }
    std::fs::write(root.join(".gitattributes"), "*.txt filter=slow\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "base"]);
    git(&["config", "filter.slow.smudge", "sleep 1; cat"]);
    let (tx, rx) = bounded(2);
    let mut hosts = Hosts::new(tx);
    let generation = ConnectionId::fresh();
    hosts.connect(Target::Local, generation).unwrap();
    assert!(matches!(rx.recv_timeout(Duration::from_secs(3)), Ok(HostEvent::Ready { .. })));
    hosts.activate(generation);
    let cancel = Cancellation::default();
    let copy = dir.join("main-slow");
    let result = thread::scope(|scope| {
        let request = Request::Utility { cwd: root.to_str().unwrap().into(), operation: Utility::WorktreeBranch("slow".into()) };
        let running = scope.spawn(|| hosts.request(&Target::Local, request, &cancel));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !copy.join("1.txt").exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(POLL);
        }
        std::fs::write(copy.join("own.txt"), "mine").unwrap();
        cancel.cancel();
        running.join().unwrap()
    });
    assert_eq!(result.unwrap_err().to_string(), syntra_core::git::COPY_UNFINISHED);
    git(&["rev-parse", "--verify", "refs/heads/slow"]);
    hosts.send(HostCommand::Shutdown { generation, deadline: Instant::now() + Duration::from_secs(1) }).unwrap();
    assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(HostEvent::Drained { .. })));
    drop(hosts);
    assert_eq!(std::fs::read_to_string(copy.join("own.txt")).unwrap(), "mine");
    assert!(copy.join(".git").is_file() && copy.join("1.txt").is_file());
    let deadline = Instant::now() + Duration::from_secs(3);
    while let Err(error) = std::fs::remove_dir_all(&dir) {
        assert!(error.raw_os_error() == Some(32) && Instant::now() < deadline, "{error}");
        thread::sleep(POLL);
    }
}

#[test]
fn write_credit_tags_cannot_collide_with_messages() {
    for tag in [None, Some(NativeId::from("syntra:line")), Some(NativeId::from("")), Some(NativeId::from("++"))] {
        assert_eq!(message_tag(wire_tag(tag.clone())), tag);
    }
}
