#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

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
