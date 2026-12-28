#![allow(clippy::unwrap_used)]
use super::*;
use dbus::channel::Channel;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use syntra_core::ids::{ProjectId, SessionId};
use syntra_core::transcript::BlockId;

struct Bus(Child);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Wake;
impl Waker for Wake {
    fn wake(&self) {}
}

#[test]
#[ignore = "starts a private dbus-daemon without accessing the desktop"]
fn private_bus_delivers_and_routes_the_default_action_once() {
    let mut daemon = Bus(Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(Stdio::piped()).spawn().unwrap());
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let connect = || {
        let mut channel = Channel::open_private(address.trim()).unwrap();
        channel.register().unwrap();
        Connection::from(channel)
    };
    let server = connect();
    server.request_name(SERVICE, false, false, true).unwrap();
    let mut client = Session::listen(connect()).unwrap();
    let service = std::thread::spawn(move || {
        let bus = server.channel();
        loop {
            let msg = bus.blocking_pop_message(TIMEOUT).unwrap().unwrap();
            if msg.msg_type() != MessageType::MethodCall {
                continue;
            }
            let Some(member) = msg.member() else { continue };
            let reply = msg.method_return();
            match &*member {
                "GetCapabilities" => bus.send(reply.append1(vec!["actions"])).unwrap(),
                "Get" => bus.send(reply.append1(Variant(false))).unwrap(),
                "Notify" => {
                    let (app, _, _, title, body) = msg.read5::<String, u32, String, String, String>().unwrap();
                    assert_eq!((app.as_str(), title.as_str(), body.as_str()), ("Syntra", "Example", "&lt;test&gt;"));
                    bus.send(reply.append1(42u32)).unwrap();
                    for _ in 0..2 {
                        bus.send(Message::new_signal(PATH, SERVICE, "ActionInvoked").unwrap().append2(42u32, "default")).unwrap();
                    }
                    bus.flush();
                    break;
                }
                _ => continue,
            };
            bus.flush();
        }
    });
    let destination = Some(Destination { session: SessionId(5), project: ProjectId(7), block: Some(BlockId(30)) });
    assert_eq!(client.access().unwrap(), Access::Available);
    client.show(Alert { title: "Example".into(), body: "<test>".into(), sound: false, quiet: true, destination }).unwrap();
    service.join().unwrap();
    let (tx, rx) = bounded(4);
    let sink = Sink { tx, waker: Arc::new(Wake) };
    for _ in 0..50 {
        assert!(client.receive(&sink));
        if !rx.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(rx.try_recv(), Ok(Response::Activate(id)) if id == destination));
    assert!(client.receive(&sink));
    assert!(rx.is_empty());
}
