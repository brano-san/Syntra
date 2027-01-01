#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::{
    event::SessionEvent,
    session::{Change, Resume, SessionState},
    transcript::{BlockId, Body},
};

pub(crate) fn assert_exit_closes_the_turn_once(session: SessionId, connection: ConnectionId, outs: Vec<Outbox>) {
    let mut state = SessionState::new(session, Resume::default());
    state.connecting(connection);
    let (mut ended, mut lost) = (0, 0);
    for routed in outs.into_iter().flat_map(|out| out.events) {
        ended += usize::from(routed.scope == Scope::Foreground && matches!(routed.event, AgentEvent::TurnEnded { .. }));
        lost += usize::from(matches!(routed.event, AgentEvent::Disconnected { .. }));
        let began = matches!(routed.event, AgentEvent::TurnStarted { .. });
        state.apply(SessionEvent { session, scope: routed.scope, connection, at_ms: 5000, event: routed.event });
        if began {
            state.apply(SessionEvent { session, scope: Scope::Foreground, connection, at_ms: 5000, event: AgentEvent::TextDelta { key: "reply".into(), text: "partial reply".into() } });
        }
    }
    assert_eq!((ended, lost), (0, 1));
    let batch = state.take_batch().unwrap();
    let turns: Vec<_> = batch.changes.iter().filter_map(|change| if let Change::Turn(turn) = change { Some(turn) } else { None }).collect();
    assert_eq!(turns.len(), 1);
    assert!(!turns[0].completed && !turns[0].failed && !turns[0].interrupted && turns[0].end > turns[0].first);
    let notes: Vec<BlockId> = state.transcript().live().filter(|block| matches!(&block.body, Body::Notice { text, .. } if text.contains("the connection was lost"))).map(|block| block.id).collect();
    assert_eq!(notes, [BlockId(turns[0].end - 1)]);
    let status = state.status();
    assert!(status.turn.is_none() && status.last_outcome == Some(TurnOutcome::Unknown));
    assert!(status.failure.is_some() && status.finished_turns == 0);
}
