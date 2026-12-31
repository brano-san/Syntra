use super::*;
use crate::event::{Operation, OperationKind, OperationResult, OperationStatus};
use crate::ids::NativeId;
use crate::transcript::{Transcript, OUTPUT_TAIL_LIMIT};

fn key(name: &str) -> NativeId {
    name.into()
}

fn command() -> Operation {
    Operation { invocation: None, kind: OperationKind::Command, title: "run".into(), input: None, cwd: None, paths: Vec::new(), background: false }
}

fn assert_mirrors(transcript: &Transcript, document: &Document) {
    assert_eq!(transcript.len(), document.len());
    for block in transcript.live() {
        assert_eq!(**document.block(block.id).unwrap(), *block);
    }
    let weights: usize = document.loaded.values().map(|loaded| loaded.weight).sum();
    assert_eq!(weights, document.loaded_bytes());
}

#[test]
fn the_mirror_equals_the_source_after_any_flush_schedule() {
    for every in 1..12 {
        let (mut transcript, mut document) = (Transcript::default(), Document::default());
        for step in 0..240u32 {
            let name = key(&format!("{}", step / 12));
            match step % 12 {
                0 => transcript.operation_started(1, &name, command()),
                1..=4 => transcript.operation_output(&name, &"строка\n".repeat(3_000)),
                5 if step % 24 < 12 => transcript.operation_finished(2, &name, OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() }),
                6..=9 => transcript.text_delta(3, &name, "часть\n"),
                10 => transcript.text_finished(4, &name, "часть\nчасть\nчасть\nчасть\n"),
                _ => {}
            }
            if step % every == 0 {
                for patch in transcript.take_patches() {
                    document.apply(patch);
                }
            }
        }
        for patch in transcript.take_patches() {
            document.apply(patch);
        }
        assert_mirrors(&transcript, &document);
    }
}

#[test]
fn shedding_keeps_the_visible_range_and_reports_what_to_load() {
    let mut transcript = Transcript::default();
    for n in 0..100 {
        transcript.text_finished(n, &key(&n.to_string()), &"x".repeat(1000));
    }
    let mut document = Document::default();
    for patch in transcript.take_patches() {
        document.apply(patch);
    }
    document.shed(20_000, 40..45);
    assert!(document.loaded_bytes() <= 20_000);
    assert_eq!(document.missing(40..45), None);
    assert_eq!(document.missing(38..47), Some(38..47));
    assert_eq!(document.len(), 100);
    document.supply((38..40).map(|id| transcript.block(BlockId(id)).unwrap().clone()));
    assert_eq!(document.missing(38..45), None);
}

#[test]
fn a_late_load_never_replaces_a_newer_revision() {
    let mut transcript = Transcript::default();
    transcript.text_delta(1, &key("m"), "old");
    let mut document = Document::default();
    transcript.take_patches().into_iter().for_each(|patch| _ = document.apply(patch));
    let stale = document.block(BlockId(0)).unwrap().clone();
    transcript.text_delta(1, &key("m"), " new");
    transcript.take_patches().into_iter().for_each(|patch| _ = document.apply(patch));
    document.supply([stale]);
    assert_mirrors(&transcript, &document);
}

#[test]
fn output_mirrors_keep_the_same_bounded_tail() {
    let mut transcript = Transcript::default();
    transcript.operation_started(1, &key("c"), command());
    let mut document = Document::default();
    transcript.take_patches().into_iter().for_each(|patch| _ = document.apply(patch));
    transcript.operation_output(&key("c"), &"a".repeat(OUTPUT_TAIL_LIMIT * 3));
    transcript.take_patches().into_iter().for_each(|patch| _ = document.apply(patch));
    assert_mirrors(&transcript, &document);
}

#[test]
fn output_while_loading_or_after_shed_requires_every_operation_to_catch_up() {
    for shed in [false, true] {
        let id = BlockId(0);
        let mut transcript = Transcript::default();
        for name in ["a", "b"] {
            transcript.operation_started(1, &key(name), command());
            transcript.operation_output(&key(name), "line 1\n");
        }
        transcript.take_patches();
        let stale = transcript.block(id).unwrap().clone();
        let mut document = Document::new(vec![BlockMeta::of(&stale)]);
        if shed {
            assert!(document.supply([stale.clone()]));
            document.shed(0, 0..0);
        }
        transcript.operation_output(&key("a"), "ERROR 2\n");
        let partial = transcript.block(id).unwrap().clone();
        transcript.operation_output(&key("b"), "other\n");
        for patch in transcript.take_patches() {
            assert_eq!(document.apply(patch), Applied::Missing(id));
        }
        assert!(!document.supply([stale]));
        assert!(!document.supply([partial]));
        assert_eq!(document.missing(0..1), Some(0..1));
        assert!(document.supply([transcript.block(id).unwrap().clone()]));
        transcript.operation_output(&key("a"), "line 3\n");
        apply_all(&mut transcript, &mut document);
        assert_mirrors(&transcript, &document);
    }
}

#[test]
fn continuous_output_becomes_visible_while_reads_are_always_one_chunk_behind() {
    let id = BlockId(0);
    let mut transcript = Transcript::default();
    transcript.operation_started(1, &key("a"), command());
    transcript.operation_output(&key("a"), "start\n");
    transcript.take_patches();
    let mut document = Document::new(vec![BlockMeta::of(transcript.block(id).unwrap())]);
    for step in 0..16 {
        let previous = transcript.block(id).unwrap().clone();
        transcript.operation_output(&key("a"), &format!("line {step}\n"));
        apply_all(&mut transcript, &mut document);
        if document.missing(0..1).is_some() {
            assert!(!document.supply([previous.clone()]));
        }
        if step >= 2 {
            assert_eq!(document.block(id), Some(&previous));
        }
    }
    assert!(document.output_refresh(id).is_some());
    assert!(document.supply([transcript.block(id).unwrap().clone()]));
    assert_eq!(document.missing(0..1), None);
    assert!(document.output_refresh(id).is_none());
    assert_mirrors(&transcript, &document);
}

#[test]
fn output_gap_reloads_instead_of_truncating_the_tail() {
    let mut transcript = Transcript::default();
    let mut document = Document::default();
    transcript.operation_started(1, &key("a"), command());
    transcript.operation_output(&key("a"), "one");
    apply_all(&mut transcript, &mut document);
    transcript.operation_output(&key("a"), "two");
    transcript.take_patches();
    let stale = transcript.block(BlockId(0)).unwrap().clone();
    transcript.operation_output(&key("a"), "three");
    assert_eq!(document.apply(transcript.take_patches().pop().unwrap()), Applied::Missing(BlockId(0)));
    assert!(!document.supply([stale]));
    transcript.operation_finished(2, &key("a"), OperationResult { output: Some("new".into()), status: OperationStatus::Succeeded, ..OperationResult::running() });
    assert!(document.supply([transcript.block(BlockId(0)).unwrap().clone()]));
    assert_mirrors(&transcript, &document);
}

#[test]
fn a_body_older_than_a_dropped_change_is_refused() {
    let mut transcript = Transcript::default();
    let mut document = Document::default();
    transcript.text_delta(1, &key("m"), "A");
    apply_all(&mut transcript, &mut document);
    let stale = document.block(BlockId(0)).unwrap().clone();
    document.shed(0, 0..0);
    transcript.text_delta(1, &key("m"), "B\nC");
    let applied: Vec<Applied> = transcript.take_patches().into_iter().map(|patch| document.apply(patch)).collect();
    assert_eq!(applied, [Applied::Missing(BlockId(0))]);
    assert_eq!(document.metas()[0], BlockMeta { kind: BlockKind::Assistant, bytes: 4, lines: 2 });
    assert!(!document.supply([stale]));
    assert!(document.block(BlockId(0)).is_none());
    assert!(document.supply([transcript.block(BlockId(0)).unwrap().clone()]));
    assert_mirrors(&transcript, &document);
}

#[test]
fn a_patch_older_than_the_loaded_body_changes_nothing() {
    let mut transcript = Transcript::default();
    transcript.text_delta(1, &key("m"), "A");
    let first = transcript.take_patches();
    transcript.text_delta(1, &key("m"), "B");
    let second = transcript.take_patches();
    transcript.text_finished(1, &key("m"), "Z");
    let mut document = Document::new(vec![BlockMeta { kind: BlockKind::Assistant, bytes: 1, lines: 1 }]);
    document.supply([transcript.block(BlockId(0)).unwrap().clone()]);
    for patch in first.into_iter().chain(second) {
        assert_eq!(document.apply(patch), Applied::Nothing);
    }
    for patch in transcript.take_patches() {
        document.apply(patch);
    }
    assert_mirrors(&transcript, &document);
}

fn apply_all(transcript: &mut Transcript, document: &mut Document) {
    for patch in transcript.take_patches() {
        document.apply(patch);
    }
}

#[test]
fn first_new_prompt_keeps_large_history_indexes_compact() {
    let user = BlockMeta { kind: BlockKind::User, bytes: 42, lines: 1 };
    let reply = BlockMeta { kind: BlockKind::Assistant, ..user };
    let mut document = Document::new((0..100_000).map(|i| if i % 2 == 0 { user } else { reply }).collect());
    assert_eq!(document.prompts.capacity(), 50_000);
    document.set_meta(BlockId(100_000), user);
    assert_eq!(document.prompts().last(), Some(&BlockId(100_000)));
    assert!(document.prompts.capacity() < 54_000);
    assert!(document.metas.capacity() < 107_000);
    document.set_meta(BlockId(99_999), user);
    assert_eq!(&document.prompts()[49_999..], &[BlockId(99_998), BlockId(99_999), BlockId(100_000)]);
    document.set_meta(BlockId(99_999), reply);
    assert_eq!(&document.prompts()[49_999..], &[BlockId(99_998), BlockId(100_000)]);
}

#[test]
fn a_late_confirmation_links_the_answers_of_an_unloaded_prompt() {
    use crate::records::{QuestionPair, QuestionReply};
    use crate::transcript::Delivery;
    for loaded in [true, false] {
        let pair = QuestionPair { request: key("ask"), source: BlockId(0), question: "q".into(), order: 0, text: "Which?".into(), answer: "Left".into() };
        let reply = QuestionReply { session: crate::ids::SessionId(1), pairs: vec![pair], delivery: Delivery::Unconfirmed };
        let mut block = Block { id: BlockId(1), at_ms: 1, revision: 4, body: Body::User { answers: Some(Arc::new(reply)), key: key("m"), text: "Left".into(), attachments: vec![], steering: false, delivery: Delivery::Unconfirmed } };
        let meta = BlockMeta::of(&block);
        let mut document = Document::new(vec![meta, meta]);
        if loaded {
            document.supply([Arc::new(block.clone())]);
        }
        assert!(document.answered_question(BlockId(0)).is_none());
        let applied = document.apply(Patch::ConfirmDelivery { block: BlockId(1), revision: 5, key: key("m") });
        assert_eq!(applied, if loaded { Applied::Changed(BlockId(1)) } else { Applied::Missing(BlockId(1)) });
        if !loaded {
            assert!(block.body.confirm_delivery(&key("m")));
            assert!(!block.body.confirm_delivery(&key("m")));
            block.revision = 5;
            assert!(document.supply([Arc::new(block)]));
        }
        assert_eq!(document.answered_question(BlockId(0)).unwrap().answer, "Left");
        let Body::User { answers: Some(reply), delivery, .. } = &document.block(BlockId(1)).unwrap().body else { panic!() };
        assert_eq!((reply.delivery, *delivery), (Delivery::Accepted, Delivery::Accepted));
    }
}
