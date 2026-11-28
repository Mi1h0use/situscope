//! A small TCP server that speaks the bridge protocol to any number of
//! displays, fed from a generator or a recording.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use situ_proto::{encode, EntityKind, ServerMessage};

#[derive(Default)]
struct Shared {
    clients: Vec<TcpStream>,
    /// Last message per entity, replayed to displays that connect later.
    cache: BTreeMap<String, String>,
    hello: String,
}

#[derive(Clone)]
pub struct Broadcaster {
    shared: Arc<Mutex<Shared>>,
}

impl Broadcaster {
    /// Starts accepting displays on `listener` in a background thread.
    pub fn start(listener: TcpListener, hello: &ServerMessage) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            hello: encode(hello),
            ..Shared::default()
        }));
        let accept_shared = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = accept_shared.clone();
                std::thread::spawn(move || admit(stream, shared));
            }
        });
        Self { shared }
    }

    /// Sends a message to every display and remembers it for late joiners.
    pub fn publish(&self, msg: &ServerMessage) {
        let line = encode(msg);
        let mut shared = self.shared.lock().unwrap();
        match msg {
            ServerMessage::Target(t) => {
                shared
                    .cache
                    .insert(format!("a:{}:t", t.callsign), line.clone());
            }
            ServerMessage::FlightPlan(f) => {
                shared
                    .cache
                    .insert(format!("a:{}:f", f.callsign), line.clone());
            }
            ServerMessage::Controller(c) => {
                shared
                    .cache
                    .insert(format!("c:{}", c.callsign), line.clone());
            }
            ServerMessage::Remove(r) => match r.kind {
                EntityKind::Aircraft => {
                    shared.cache.remove(&format!("a:{}:t", r.callsign));
                    shared.cache.remove(&format!("a:{}:f", r.callsign));
                }
                EntityKind::Target => {
                    shared.cache.remove(&format!("a:{}:t", r.callsign));
                }
                EntityKind::Controller => {
                    shared.cache.remove(&format!("c:{}", r.callsign));
                }
            },
            // Each display gets its own hello/synced when it is admitted.
            ServerMessage::Hello(_) | ServerMessage::Synced => return,
            ServerMessage::Error(_) | ServerMessage::Unknown => {}
        }
        shared.clients.retain_mut(|c| send_line(c, &line).is_ok());
    }

    pub fn client_count(&self) -> usize {
        self.shared.lock().unwrap().clients.len()
    }
}

fn send_line(stream: &mut TcpStream, line: &str) -> std::io::Result<()> {
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")
}

fn admit(mut stream: TcpStream, shared: Arc<Mutex<Shared>>) {
    let _ = stream.set_nodelay(true);
    // The display speaks first; do not let a silent peer hold a thread.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut first = String::new();
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    if BufReader::new(reader).read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    if !matches!(
        situ_proto::decode_client(first.trim()),
        Ok(situ_proto::ClientMessage::Hello(_))
    ) {
        return;
    }
    let _ = stream.set_read_timeout(None);
    // A display that stops reading must not stall the others.
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    // Hold the lock across the dump so no update can slip in between the
    // snapshot and the client joining the broadcast list.
    let mut guard = shared.lock().unwrap();
    let mut ok = send_line(&mut stream, &guard.hello).is_ok();
    for line in guard.cache.values() {
        ok = ok && send_line(&mut stream, line).is_ok();
    }
    ok = ok && send_line(&mut stream, &encode(&ServerMessage::Synced)).is_ok();
    if ok {
        guard.clients.push(stream);
    }
}
