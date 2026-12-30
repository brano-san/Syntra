#![allow(clippy::unwrap_used)]
use super::*;
use syntra_host::proto::HostErrorKind;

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

#[test]
fn write_credit_tags_cannot_collide_with_messages() {
    for tag in [None, Some(NativeId::from("syntra:line")), Some(NativeId::from("")), Some(NativeId::from("++"))] {
        assert_eq!(message_tag(wire_tag(tag.clone())), tag);
    }
}
