use super::*;

#[test]
fn ids_stay_above_everything_already_stored() {
    let ahead = next_id() + (1 << 40);
    allocate_above(ahead);
    let first = SessionId::fresh();
    assert!(first.0 > ahead);
    assert!(SessionId::fresh() > first);
}
