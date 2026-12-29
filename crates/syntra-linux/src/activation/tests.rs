use super::*;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use wayland_client::protocol::wl_compositor::WlCompositor;

delegate_noop!(Ignored: WlCompositor);
delegate_noop!(Ignored: ignore WlSurface);

struct Compositor(UnixStream);

impl Compositor {
    fn send(&mut self, object: u32, opcode: u32, body: &[u8]) -> std::io::Result<()> {
        let mut message = object.to_ne_bytes().to_vec();
        message.extend((((body.len() as u32 + 8) << 16) | opcode).to_ne_bytes());
        message.extend(body);
        self.0.write_all(&message)
    }

    fn receive(&mut self) -> std::io::Result<(u32, u32, Vec<u8>)> {
        let mut header = [0; 8];
        self.0.read_exact(&mut header)?;
        let (object, rest) = (word(&header, 0), word(&header, 4));
        let mut body = vec![0; (rest >> 16) as usize - 8];
        self.0.read_exact(&mut body)?;
        Ok((object, rest & 0xffff, body))
    }

    fn global(&mut self, registry: u32, name: u32, interface: &str) -> std::io::Result<()> {
        let mut body = name.to_ne_bytes().to_vec();
        body.extend((interface.len() as u32 + 1).to_ne_bytes());
        body.extend(interface.as_bytes());
        body.resize(body.len() + 4 - interface.len() % 4, 0);
        body.extend(1u32.to_ne_bytes());
        self.send(registry, 0, &body)
    }

    fn activation(mut self) -> std::io::Result<(String, u32, u32)> {
        let (mut registries, mut late) = (Vec::new(), None);
        let (mut compositor, mut manager, mut surface) = (0, 0, 0);
        loop {
            let (object, opcode, body) = self.receive()?;
            match (object, opcode) {
                (1, 0) => {
                    if let Some(registry) = late.take_if(|_| manager != 0) {
                        self.global(registry, 3, "wl_output")?;
                    }
                    self.send(word(&body, 0), 0, &0u32.to_ne_bytes())?;
                    self.send(1, 1, &body[..4])?;
                }
                (1, 1) => {
                    registries.push(word(&body, 0));
                    self.global(word(&body, 0), 1, "wl_compositor")?;
                    self.global(word(&body, 0), 2, "xdg_activation_v1")?;
                    if registries.len() == 2 {
                        late = Some(word(&body, 0));
                    }
                }
                (_, 0) if registries.contains(&object) => {
                    let created = word(&body, body.len() - 4);
                    *if word(&body, 0) == 1 { &mut compositor } else { &mut manager } = created;
                }
                (_, 0) if object == compositor => surface = word(&body, 0),
                (_, 2) if object == manager => {
                    let length = word(&body, 0) as usize;
                    return Ok((String::from_utf8_lossy(&body[4..3 + length]).into_owned(), word(&body, body.len() - 4), surface));
                }
                _ => {}
            }
        }
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes[at..].first_chunk().map_or(0, |chunk| u32::from_ne_bytes(*chunk))
}

#[test]
fn a_token_activates_the_existing_surface() {
    let (client, server) = UnixStream::pair().unwrap();
    server.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    let compositor = std::thread::spawn(move || Compositor(server).activation().unwrap());
    let connection = Connection::from_socket(client).unwrap();
    let (globals, queue) = registry_queue_init::<Ignored>(&connection).unwrap();
    let surface = globals.bind::<WlCompositor, _, _>(&queue.handle(), 1..=1, ()).unwrap().create_surface(&queue.handle(), ());
    // SAFETY: The connection and the surface stay alive until the end of the test.
    let mut activation = unsafe { Activation::attach(connection.backend().display_ptr().cast(), surface.id().as_ptr().cast()) }.unwrap();
    connection.roundtrip().unwrap();
    let knows_late = |activation: &Activation| activation._globals.contents().with_list(|list| list.iter().any(|global| global.name == 3));
    assert!(!knows_late(&activation));
    activation.dispatch();
    assert!(knows_late(&activation));
    assert!(!activation.activate("token\0-6"));
    assert!(!activation.activate(&"x".repeat(5000)));
    assert!(activation.activate("token-7"));
    let (token, target, created) = compositor.join().unwrap();
    assert_eq!(token, "token-7");
    assert!(target != 0 && target == created);
}
