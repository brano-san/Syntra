#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

fn client(server: &Server, key: u8) -> Vec<u8> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(server.certificate.clone().into()).unwrap();
    #[expect(deprecated, reason = "Use the same TLS provider as the LAN listener")]
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_protocol_versions(&[&rustls::version::TLS13]).unwrap().with_root_certificates(roots).with_no_client_auth();
    let tls = rustls::ClientConnection::new(Arc::new(cfg), (*server.address.ip()).into()).unwrap();
    let tcp = TcpStream::connect(server.address).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut conn = rustls::StreamOwned::new(tls, tcp);
    let mut proof = [key; 33];
    proof[0] = 1;
    conn.write_all(&proof).unwrap();
    let mut status = [0];
    conn.read_exact(&mut status).unwrap();
    let mut reply = vec![
        status[0];
        match status[0] {
            1 => 5,
            2 => 20,
            _ => 1,
        }
    ];
    conn.read_exact(&mut reply[1..]).unwrap();
    reply
}

#[test]
fn pinned_tls_needs_desktop_consent_and_revocation_ends_access() {
    let server = Server::bind(Ipv4Addr::LOCALHOST, Ipv4Addr::new(255, 0, 0, 0)).unwrap();
    let (events, state) = bounded(5);
    let (tx, rx) = bounded(1);
    let gate = Gate::default();
    let PhoneStatus::Pairing { width, modules, .. } = server.qr().unwrap() else { panic!() };
    assert_eq!(width * width, modules.len());
    assert!(!server.local_peer(Ipv4Addr::new(10, 0, 0, 123)));
    thread::scope(|scope| {
        let worker = scope.spawn(|| server.listen(&events, rx, &gate));
        struct Stop<'a>(&'a Gate);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.closed.store(true, Ordering::Release);
            }
        }
        let _stop = Stop(&gate);
        let answer = client(&server, 22);
        let PhoneStatus::Verify { request, code, .. } = state.recv_timeout(Duration::from_secs(2)).unwrap() else { panic!() };
        assert_eq!(answer[0], 1);
        assert_eq!(&answer[1..], code.to_be_bytes());
        gate.confirmed.store(request.wrapping_add(1), Ordering::Release);
        assert_eq!(client(&server, 44), vec![0]);
        assert_eq!(client(&server, 22), answer);
        gate.confirmed.store(request, Ordering::Release);
        assert!(matches!(state.recv_timeout(Duration::from_secs(2)).unwrap(), PhoneStatus::Linked(_)));
        tx.send(SnapshotData { at: unix_ms(), rows: vec![(1, 19, 2)] }).unwrap();
        let data = client(&server, 22);
        assert_eq!(data[0], 2);
        assert_eq!(&data[9..12], &[1, 1, 2]);
        assert_eq!(&data[12..], 19u64.to_be_bytes());
        assert_eq!(client(&server, 44), vec![0]);
        tx.send(SnapshotData { at: unix_ms() - 10_000, rows: vec![(1, 19, 2)] }).unwrap();
        assert_eq!(client(&server, 22), vec![3]);
        gate.closed.store(true, Ordering::Release);
        worker.join().unwrap().unwrap();
    });
    let old = server.address;
    drop(server);
    assert!(TcpStream::connect_timeout(&old.into(), Duration::from_secs(1)).is_err());
}

#[test]
#[ignore = "runs the Android protocol client on a local JVM"]
fn android_pairing() {
    let server = Server::bind(Ipv4Addr::LOCALHOST, Ipv4Addr::new(255, 0, 0, 0)).unwrap();
    let (events, state) = bounded(5);
    let (tx, rx) = bounded(1);
    let gate = Gate::default();
    let mut child = std::process::Command::new("java").args(["-cp", &std::env::var("SYNTRA_PHONE_CLIENT").unwrap(), "io.syntra.phone.ProtocolTest", &server.link()]).spawn().unwrap();
    thread::scope(|scope| {
        let worker = scope.spawn(|| server.listen(&events, rx, &gate));
        let result = state.recv_timeout(Duration::from_secs(8));
        if let Ok(PhoneStatus::Verify { request, .. }) = result {
            tx.send(SnapshotData { at: unix_ms(), rows: vec![(1, 19, 2)] }).unwrap();
            gate.confirmed.store(request, Ordering::Release);
        }
        let status = child.wait();
        gate.closed.store(true, Ordering::Release);
        worker.join().unwrap().unwrap();
        assert!(status.unwrap().success());
    });
}
