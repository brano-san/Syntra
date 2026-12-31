#![allow(clippy::unwrap_used)]
use super::*;

fn view(items: &[&Arc<QueueItem>], busy: bool) -> QueueView {
    QueueView { items: items.iter().map(|item| (*item).clone()).collect(), busy, ..Default::default() }
}

#[test]
fn a_removed_message_stays_available_until_it_is_back_in_the_queue() {
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "Keep me".into(), ..Default::default() } });
    let mut panel = PanelState::default();
    let mut sweep = |panel: &mut PanelState| {
        panel.save_due(SessionId(1), &ProviderSettings::default(), Instant::now(), false, &mut Vec::new());
        panel.removed.is_some()
    };
    panel.update(view(&[], false));
    panel.removed(item.clone(), 0, QueueOrigin::Paused(QueuePause::Stop));
    panel.removed.as_mut().unwrap().2 = Instant::now();
    assert!(matches!(panel.undo(&item.message), Some(QueueAction::Restore(restored, 0, _)) if restored == item));
    panel.update(view(&[], true));
    assert!(panel.undo(&item.message).is_none());
    assert!(sweep(&mut panel));
    panel.update(view(&[], false));
    assert!(sweep(&mut panel));
    assert!(panel.undo(&item.message).is_some());
    panel.update(view(&[&item], true));
    panel.update(view(&[&item], false));
    assert!(!sweep(&mut panel));
    panel.removed(item, 0, QueueOrigin::Paused(QueuePause::Stop));
    panel.removed.as_mut().unwrap().2 = Instant::now();
    assert!(!sweep(&mut panel));
}
