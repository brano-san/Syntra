use super::{Report, Role, Run, Samples, Stage, Start, ready, ready_with, released, until};
use std::path::Path;
use syntra_core::{
    event::{Scope, SessionEvent},
    ids::{ConnectionId, SessionId},
    session::SessionState,
    transcript::Body,
};
use syntra_lab::{Style, corpus};
use syntra_store::Store;

fn append(path: &Path, session: SessionId, style: Style) -> String {
    let store = Store::open(path).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    let chat = snapshot.sessions.iter().find(|s| s.meta.id == session).unwrap();
    let mut state = SessionState::new(session, chat.resume());
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    for (i, event) in corpus(84_000, style, 42).enumerate() {
        assert!(state.apply(SessionEvent { session, connection, scope: Scope::Foreground, at_ms: chat.meta.active_ms + i as i64, event }));
    }
    let ticket = store.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap();
    store.flush().unwrap();
    ticket.wait().unwrap();
    let page = store.blocks(session, Scope::Foreground, chat.blocks..u32::MAX).unwrap().wait().unwrap();
    assert_eq!(page.blocks.len(), 2);
    let last = &page.blocks[1];
    let Body::Assistant { text, complete: true, .. } = &last.body else { panic!("missing completed reply") };
    assert!(text.len() > 512 << 10);
    assert_eq!(text.split_whitespace().count(), 84_000);
    println!("single {style:?}: {} bytes", text.len());
    let end = last.id.0 + 1;
    format!("{end} / {end}")
}

#[test]
#[ignore = "requires a syntra-lab seed, profile measure and --test-threads=1"]
fn first_open_of_large_reply() {
    let run = Run::new();
    let path = run.folder.join("syntra.db");
    let paragraph = append(&path, SessionId(104), Style::GiantParagraph);
    let code = append(&path, SessionId(108), Style::GiantBlock);
    let mut report = Report::default();
    for (key, title, end, first, warm) in [('2', "Chat 004", paragraph, "paragraph.first", "paragraph.warm"), ('3', "Chat 008", code, "code.first", "code.warm")] {
        let mut initial = Samples::default();
        let mut repeat = Samples::default();
        for trial in 0..20 {
            let mut stage = Stage::open(false, 1600, 900, 1.);
            until(&mut stage, |tree| (0..4).all(|p| ready(tree, &format!("Chat {p:03}"), None)));
            for (samples, name) in [(&mut initial, first), (&mut repeat, warm)] {
                let start = Start::now();
                stage.ctrl(key);
                stage.screen.draw_and_wait().unwrap();
                until(&mut stage, |tree| ready_with(tree, title, Some(&end), |t| t.role == Role::Text && if key == '2' { t.name.len() > 80 } else { t.name.contains("sample_") }));
                samples.add(&start);
                samples.snapshot();
                if trial == 0 {
                    stage.shot(name);
                }
                stage.ctrl('1');
                stage.screen.draw_and_wait().unwrap();
                until(&mut stage, |tree| ready(tree, "Chat 000", None));
            }
            stage.close();
            released(&path);
        }
        report.push(first, initial);
        report.push(warm, repeat);
    }
    report.print();
}
