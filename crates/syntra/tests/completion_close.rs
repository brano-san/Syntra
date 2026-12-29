mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn closing_a_finished_split_clears_its_badges_and_keeps_history_across_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1360, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.event(Event::Focus(false));
    s.say(0, "text Finished review");
    let other = s.in_pane(1, Role::Edit, "Write");
    s.hit(other.bounds);
    s.event(Event::Focus(true));
    let marked = "text Finished review · Finished";
    s.wait("completion in the visible unfocused pane", |t| has(t, Role::Tab, marked) && has(t, Role::TreeItem, marked) && has(t, Role::Button, marked));
    let close = s.in_pane(0, Role::Button, "Close tab");
    s.move_to(center(close.bounds));
    s.shot("01-finished");
    s.hit(close.bounds);
    s.shot("02-closed");
    assert!(!has(&s.tree(), Role::Tab, "text Finished review"));
    assert!(!has(&s.tree(), Role::TreeItem, marked));
    assert!(!has(&s.tree(), Role::Button, marked));
    s = s.restart(false, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("history remains after restart", |t| has(t, Role::TreeItem, "text Finished review"));
    assert!(!has(&s.tree(), Role::TreeItem, marked));
    assert!(!has(&s.tree(), Role::Button, marked));
    s.click(Role::TreeItem, "text Finished review");
    s.answer("Finished review");
    assert!(!has(&s.tree(), Role::Tab, marked));
    s.shot("03-reopened");
    s.close();
}
