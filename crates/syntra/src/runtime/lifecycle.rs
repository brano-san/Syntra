use super::*;
use syntra_core::phrase;
use syntra_core::records::SavedContext;
use syntra_providers::Sharing;

pub(super) struct Stop {
    connection: ConnectionId,
    turn: NativeId,
    probe: Option<Instant>,
    timeout: Instant,
}

impl Stop {
    pub(super) fn new(now: Instant, connection: ConnectionId, turn: NativeId) -> Self {
        Self { connection, turn, probe: Some(now + Duration::from_secs(3)), timeout: now + Duration::from_secs(10) }
    }

    fn due(&self) -> Instant {
        self.probe.unwrap_or(self.timeout)
    }
}

impl Engine {
    pub(super) fn lifecycle_deadline(&self) -> Option<Instant> {
        self.sessions.values().filter_map(|s| if s.refresh_context { Some(self.now) } else { s.stop.as_ref().map(Stop::due) }).min()
    }

    pub(super) fn tick_lifecycle(&mut self) {
        let mut probes = Vec::new();
        let mut refresh = Vec::new();
        let mut unconfirmed = Vec::new();
        for (&id, slot) in &mut self.sessions {
            if std::mem::take(&mut slot.refresh_context) {
                if let Some(conn) = slot.connection().filter(|_| slot.state.status().turn.is_none()) {
                    refresh.push((id, conn));
                }
            }
            let Some(stop) = slot.stop.as_ref().filter(|stop| self.now >= stop.due()) else { continue };
            if slot.connection() != Some(stop.connection) || !slot.during(&stop.turn) {
                slot.stop = None;
            } else if self.now >= stop.timeout {
                slot.state.stop_unconfirmed(&stop.turn);
                slot.stop = None;
                unconfirmed.push(id);
            } else if let Some(stop) = slot.stop.as_mut() {
                stop.probe = None;
                probes.push((id, stop.connection, stop.turn.clone()));
            }
        }
        for id in unconfirmed {
            self.forget_resume(id);
        }
        for (id, conn, turn) in probes {
            if self.processes.get(&conn).is_some_and(|p| p.launched && p.adapter.connection() == conn && p.members.contains(&id)) {
                self.call(conn, |a, out| a.probe_turn(id, &turn, out));
            }
        }
        for (id, conn) in refresh {
            self.refresh_context(id, conn, false);
        }
    }

    pub(super) fn end_unconfirmed(&mut self, id: SessionId, conn: ConnectionId, turn: NativeId) {
        if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.during(&turn) && s.state.status().stop_unconfirmed) {
            return;
        }
        let Some(p) = self.processes.get(&conn).filter(|p| p.launched && p.adapter.connection() == conn && p.members.contains(&id)) else { return };
        let dedicated = p.adapter.sharing() == Sharing::PerSession && p.members.len() == 1;
        self.pause_queue(id, QueuePause::Stop);
        self.abort_resume(id);
        if dedicated {
            self.stop(conn, DisconnectReason::Requested, String::new());
        } else {
            self.provider_disconnected(
                id,
                DisconnectReason::StopUnconfirmed,
                phrase!("Previous session detached. Its work may still be running. Start a new thread to continue.", "Предыдущий сеанс отсоединён. Работа могла продолжиться. Для продолжения создайте новую ветку.").into(),
                false,
            );
        }
    }

    pub(super) fn refresh_context(&mut self, id: SessionId, conn: ConnectionId, manual: bool) {
        if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.status().link == Link::Ready) {
            return;
        }
        let mut supported = false;
        self.call(conn, |adapter, out| supported = adapter.refresh_context(id, out));
        if manual && !supported {
            self.failure(Some(id), phrase!("This provider reports context during work. No separate reading is available.", "Провайдер сообщает о контексте во время работы. Отдельный запрос недоступен."));
        }
    }

    pub(super) fn save_context(&mut self, id: SessionId) {
        let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.bound && s.binding.is_none() && !s.replacing && s.meta.history.issue.is_none()) else { return };
        let status = slot.state.status();
        if status.link != Link::Ready || status.turn.is_some() && status.context.is_some() {
            return;
        }
        let Some(external) = slot.meta.external_id.clone() else { return };
        let current = status.context.map(|usage| SavedContext { external, model: status.applied.as_ref().and_then(|s| s.model.clone()), effective_model: status.effective_model.clone(), usage });
        if slot.meta.history.context != current {
            Arc::make_mut(&mut slot.meta.history).context = current;
            self.save_history(id);
        }
    }
}
