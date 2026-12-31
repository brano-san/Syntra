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
fn version_five_usage_keeps_all_counters_without_claiming_model_totals() {
    let usage = (Some(120u64), Some(8u64), Some(30u64), Some(14u64), None::<u64>, false, Some(4u64), Some(128u64));
    let old = syntra_core::transcript::TurnSummary { usage: Some(usage), tools: Some(8), first_text_ms: Some(143), ..Default::default() };
    let bytes = encode(&(5u8, 1u32, "answer", "text", true, Some(4000u64), Some(old))).unwrap();
    let Body::Assistant { summary: Some(s), .. } = body(&bytes).unwrap() else { panic!() };
    let usage = s.usage.unwrap();
    assert_eq!((usage.reasoning, usage.total, usage.main_agent_tokens, usage.usage_source), (Some(4), Some(128), None, None));
    assert_eq!((s.tools, s.first_text_ms), (Some(8), Some(143)));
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

#[test]
fn version_six_keeps_answers_usage_and_cybersecurity_records() {
    use syntra_core::{
        event::{ApprovalRequest, ApprovalSubject},
        ids::{ApprovalId, ConnectionId, NativeId, SessionId},
        records::{QuestionPair, QuestionReply},
        transcript::TurnSummary,
    };
    let reply = QuestionReply { session: SessionId(1), pairs: vec![QuestionPair { request: "r".into(), source: BlockId(2), question: "q".into(), order: 0, text: "A".into(), answer: "B".into() }], delivery: Delivery::Sent };
    let user = encode(&(6u8, 0u32, "k", "• A — B", Vec::<String>::new(), false, Delivery::Accepted, Some(&reply))).unwrap();
    assert!(matches!(body(&user).unwrap(), Body::User { answers: Some(saved), .. } if *saved == reply));
    let request = ApprovalRequest { id: ApprovalId { connection: ConnectionId(2), serial: 1 }, operation: None, blocking: true, subject: ApprovalSubject::Questions(Vec::new()), reason: None, options: vec![] };
    let approval = encode(&(6u8, 4u32, &request, None::<NativeId>, None::<u8>, Some(&reply))).unwrap();
    assert!(matches!(body(&approval).unwrap(), Body::Approval { answers: Some(saved), resolution: None, .. } if *saved == reply));
    let usage = UsageV5(LegacyUsage { input: Some(12), output: Some(3), cached_input: Some(4), cache_write: None, api_list_usd_micros: None, partial: false }, Some(1), Some(15));
    let summary = TurnSummary { started_ms: 1, ended_ms: 5, model: Some("model".into()), usage: Some(usage), ..Default::default() };
    let answer = encode(&(6u8, 1u32, "k", "text", true, Some(4u64), Some(summary))).unwrap();
    let Body::Assistant { summary: Some(summary), .. } = body(&answer).unwrap() else { panic!() };
    let usage = summary.usage.unwrap();
    assert_eq!((summary.model.as_deref(), usage.input, usage.reasoning, usage.total), (Some("model"), Some(12), Some(1), Some(15)));
    let warning = Body::Cybersecurity { severity: syntra_core::event::Severity::Warning, text: "risk".into(), detail: None, prompt: Some(BlockId(1)) };
    assert_eq!(body(&encode(&(6u8, &warning)).unwrap()).unwrap(), warning);
}
