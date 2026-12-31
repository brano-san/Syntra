#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

#[test]
fn usage_limit_decisions_are_flushed_to_disk_and_plain_readings_are_not() {
    let folder = std::env::temp_dir().join(format!("syntra-store-limits-{}-{}", std::process::id(), SessionId::fresh().0));
    std::fs::create_dir(&folder).unwrap();
    let mut store = Store::open(folder.join("db")).unwrap();
    let (writer, commands) = bounded(4);
    store.writer = Some(Arc::new(writer));
    let durable = || match commands.try_recv() {
        Ok(Command::Action(_, _, durable)) => durable,
        _ => panic!(),
    };
    let _ = store.save_limits(QuotaCache::default()).unwrap();
    assert!(durable());
    let _ = store.save_quota(QuotaCache::default()).unwrap();
    assert!(!durable());
    drop(store);
    std::fs::remove_dir_all(folder).unwrap();
}
