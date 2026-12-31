use super::*;

const HOUR: i64 = 3_600_000;
const SPRING: i64 = 1_772_953_200_000;
const AUTUMN: i64 = 1_793_512_800_000;

fn new_york(at: i64) -> i64 {
    if (SPRING..AUTUMN).contains(&at) {
        -4 * HOUR
    } else {
        -5 * HOUR
    }
}

#[test]
fn every_timestamp_uses_the_offset_in_force_at_that_moment() {
    let now = 1_772_730_000_000;
    let zone = Zone::around(now, new_york);
    for at in [now, SPRING - 1, SPRING, AUTUMN - 1, AUTUMN, 1_773_147_600_000] {
        assert_eq!(zone.offset(at), new_york(at), "{at}");
    }
    let russian = crate::strings::Lang(true);
    assert_eq!(russian.clock(zone.local(1_773_147_600_000), zone.local(now)).split_whitespace().last(), Some("09:00"));
    assert_eq!(Zone::fixed(HOUR).local(5), HOUR + 5);
    assert_eq!(Zone::default().offset(now), 0);
}
