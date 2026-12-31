use super::*;
use std::sync::mpsc;
use std::time::Duration;

struct Wake(mpsc::Sender<()>);

impl Waker for Wake {
    fn wake(&self) {
        let _ = self.0.send(());
    }
}

#[test]
fn one_owner_reconnects_without_polling_or_duplicate_workers() -> io::Result<()> {
    let key = std::env::temp_dir().join(format!("owner-test-{}", std::process::id()));
    let mut owner = Owner::open(&key)?.ok_or(io::ErrorKind::AlreadyExists)?;
    let (tx, rx) = mpsc::channel();
    assert!(Owner::open(&key)?.is_none());
    owner.listen(Arc::new(Wake(tx)))?;
    for _ in 0..3 {
        rx.recv_timeout(Duration::from_secs(3)).map_err(io::Error::other)?;
        assert!(owner.activated().is_some());
        assert!(owner.activated().is_none());
        assert!(Owner::open(&key)?.is_none());
    }
    drop(owner);
    assert!(Owner::open(&key)?.is_some());
    Ok(())
}
