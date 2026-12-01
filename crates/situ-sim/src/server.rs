//! A small TCP server that speaks the bridge protocol to any number of
//! displays, fed from a generator or a recording.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use situ_proto::{encode, ClientMessage, CommandResult, EntityKind, ServerMessage};

/// Identifies a connected display, for replies.
pub type ClientId = u64;

/// A command received from a display.
pub struct Incoming {
    pub client: ClientId,
    pub command: ClientMessage,
}

#[derive(Default)]
struct Shared {
    clients: Vec<(ClientId, TcpStream)>,
    /// Last message per entity, replayed to displays that connect later.
    cache: BTreeMap<String, String>,
    hello: String,
    next_id: ClientId,
}

#[derive(Clone)]
pub struct Broadcaster {
    shared: Arc<Mutex<Shared>>,
}

impl Broadcaster {
    /// Starts accepting displays on `listener` in a background thread.
    /// Commands the displays send come out of the returned receiver.
    pub fn start(listener: TcpListener, hello: &ServerMessage) -> (Self, Receiver<Incoming>) {
        let shared = Arc::new(Mutex::new(Shared {
            hello: encode(hello),
            ..Shared::default()
        }));
        let (tx, rx) = mpsc::channel();
        let accept_shared = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = accept_shared.clone();
                let tx = tx.clone();
                std::thread::spawn(move || admit(stream, shared, tx));
            }
        });
        (Self { shared }, rx)
    }

    /// Answers one command, to the display that sent it only.
    pub fn reply(&self, client: ClientId, result: CommandResult) {
        let line = encode(&ServerMessage::Result(result));
        let mut shared = self.shared.lock().unwrap();
        if let Some(i) = shared.clients.iter().position(|(id, _)| *id == client) {
            if send_line(&mut shared.clients[i].1, &line).is_err() {
                shared.clients.remove(i);
            }
        }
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
            ServerMessage::Asel(_) => {
                shared.cache.insert("asel".into(), line.clone());
            }
            ServerMessage::ActiveAirports(_) => {
                shared.cache.insert("airports".into(), line.clone());
            }
            // Results go to one display only, see reply().
            ServerMessage::Result(_) => return,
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
        shared
            .clients
            .retain_mut(|(_, c)| send_line(c, &line).is_ok());
    }

    pub fn client_count(&self) -> usize {
        self.shared.lock().unwrap().clients.len()
    }
}

fn send_line(stream: &mut TcpStream, line: &str) -> std::io::Result<()> {
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")
}

fn admit(mut stream: TcpStream, shared: Arc<Mutex<Shared>>, commands: Sender<Incoming>) {
    let _ = stream.set_nodelay(true);
    // The display speaks first; do not let a silent peer hold a thread.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut first = String::new();
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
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
    let id = {
        let mut guard = shared.lock().unwrap();
        let mut ok = send_line(&mut stream, &guard.hello).is_ok();
        for line in guard.cache.values() {
            ok = ok && send_line(&mut stream, line).is_ok();
        }
        ok = ok && send_line(&mut stream, &encode(&ServerMessage::Synced)).is_ok();
        if !ok {
            return;
        }
        guard.next_id += 1;
        let id = guard.next_id;
        guard.clients.push((id, stream));
        id
    };

    // From here on this thread reads the display's commands.
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let command = match situ_proto::decode_client(line.trim()) {
            Ok(ClientMessage::Hello(_)) => continue,
            Ok(command) => command,
            Err(_) => continue,
        };
        if commands
            .send(Incoming {
                client: id,
                command,
            })
            .is_err()
        {
            break;
        }
    }
    shared.lock().unwrap().clients.retain(|(c, _)| *c != id);
}
