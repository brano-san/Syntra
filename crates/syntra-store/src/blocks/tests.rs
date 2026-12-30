#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

#[test]
fn pre_summary_turn_metadata_still_decodes() {
    let bytes = encode(&(3u8, 1u32, "answer", "text", true, Some(1234u64))).unwrap();
    assert!(matches!(body(&bytes).unwrap(),Body::Assistant{text,complete:true,duration_ms:Some(1234),summary:None,..} if text=="text"));
}

#[test]
fn version_four_summaries_with_nested_usage_are_preserved() {
    let usage = (Some(120u64), Some(8u64), Some(30u64), Some(14u64), None::<u64>, false);
    let old = (1000i64, 5000i64, Some("model"), None::<String>, Some(usage), 3u32, 2u32, 1u32, Some(4u32), 71u64, 9u64, Some(2u32));
    let bytes = encode(&(4u8, 1u32, "answer", "text", true, Some(4000u64), Some(old))).unwrap();
    let Body::Assistant { summary: Some(s), .. } = body(&bytes).unwrap() else { panic!() };
    assert_eq!(s.model.as_deref(), Some("model"));
    assert_eq!((s.failed, s.succeeded, s.files, s.added, s.removed, s.agents), (1, 2, Some(4), 71, 9, Some(2)));
    assert_eq!((s.usage.unwrap().token_count(), s.usage.unwrap().hit_rate()), (Some(128), Some(25.)));
    assert_eq!((s.tool_ms, s.wait_ms, s.images, s.fast, s.usage.unwrap().reasoning), (None, None, None, None, None));
}

#[test]
fn legacy_activity_and_interleaved_events_round_trip() {
    use syntra_core::transcript::{WorkGroup, WorkItem};
    let mut group = WorkGroup::default();
    group.reasoning.push("thought".into());
    let bytes = encode(&(3u8, 2u32, &group.operations, &group.reasoning, &group.agents, &group.images)).unwrap();
    assert_eq!(body(&bytes).unwrap(), Body::Work(group.clone()));
    group.order.push(WorkItem::Reasoning);
    let block = Body::Work(group);
    assert_eq!(body(&encode(&(BODY_VERSION, &block)).unwrap()).unwrap(), block);
}

#[test]
fn read_first_generation_activity_and_compaction_without_mutating_the_profile() {
    let legacy = [1, 2, 0, 1, 3, b'o', b'l', b'd'];
    let Body::Work(work) = body(&legacy).unwrap() else { panic!() };
    assert_eq!(work.reasoning[0].as_ref(), "old");
    assert!(work.images.is_empty() && work.agents.is_empty());
    assert_eq!(body(&[1, 7, 1]).unwrap(), Body::Boundary { compacted: true, automatic: false });
    assert!(body(&[1, 7, 1, 0]).is_err());
    assert!(body(&[BODY_VERSION, 7, 1]).is_err());
    assert!(matches!(body(&[99, 7, 1]), Err(Error::UnsupportedBody(99))));
    let now = Body::Boundary { compacted: true, automatic: true };
    assert_eq!(body(&encode(&(BODY_VERSION, &now)).unwrap()).unwrap(), now);
}

#[test]
fn read_legacy_commands_and_replies_without_inventing_timing_or_streams() {
    use syntra_core::event::OperationKind;
    for version in [1u8, 2] {
        let command = ("id", (OperationKind::Command, "echo ok", Some("echo ok"), None::<String>, Vec::<String>::new(), false), 23i64);
        let result = (OperationStatus::Succeeded, Some(0i32), Some(43u64), Some("ok"), Vec::<String>::new(), None::<String>);
        let mut bytes = encode(&(version, 2u32, vec![(command, result, OutputTail::default())], vec!["thought"])).unwrap();
        if version == 2 {
            bytes.extend([0, 0]);
        }
        let Body::Work(work) = body(&bytes).unwrap() else { panic!() };
        assert_eq!(work.operations[0].operation.title, "echo ok");
        assert_eq!(work.operations[0].result.duration_ms, Some(43));
        assert_eq!(work.operations[0].result.streams, None);
        let reply = encode(&(version, 1u32, "key", "Answer", true)).unwrap();
        assert!(matches!(body(&reply).unwrap(), Body::Assistant { duration_ms: None, text, .. } if text == "Answer"));
    }
}

#[test]
fn questions_do_not_change_preexisting_user_or_approval_history() {
    use syntra_core::event::{ApprovalRequest, ApprovalSubject, ApprovalResolution};
    use syntra_core::ids::{ApprovalId, ConnectionId, NativeId};
    let request = ApprovalRequest { id: ApprovalId { connection: ConnectionId(2), serial: 1 }, operation: None, blocking: true, subject: ApprovalSubject::Questions(Vec::new()), reason: None, options: vec![] };
    for version in 1u8..=5 {
        let user = encode(&(version, 0u32, "k", "• A — B", Vec::<String>::new(), false, Delivery::Accepted)).unwrap();
        assert!(matches!(body(&user).unwrap(), Body::User { answers: None, text, .. } if text.as_ref() == "• A — B"));
        let approval = encode(&(version, 4u32, &request, None::<NativeId>, Some(ApprovalResolution::Answered))).unwrap();
        assert!(matches!(body(&approval).unwrap(), Body::Approval { answers: None, resolution: Some(ApprovalResolution::Answered), .. }));
    }
}
