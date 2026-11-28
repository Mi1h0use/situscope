//! Where traffic comes from. Every source runs on its own thread and feeds
//! the same event channel, so the rest of the application does not care
//! whether it is looking at EuroScope, a recording or synthetic traffic.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use situ_proto::{ClientHello, ClientMessage, ServerMessage, PROTOCOL_VERSION};
use situ_sim::Generator;

#[derive(Debug, Clone)]
pub enum SourceSpec {
    /// `host:port` of a bridge, plus the shared token if it wants one.
    Bridge {
        address: String,
        token: String,
    },
    Demo {
        count: usize,
    },
    Replay {
        path: PathBuf,
    },
}

pub enum SourceEvent {
    Status { text: String, connected: bool },
    Message(Box<ServerMessage>),
}

/// A running source. Dropping it stops the thread.
pub struct Source {
    pub events: Receiver<SourceEvent>,
    stop: Arc<AtomicBool>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Ctx {
    tx: Sender<SourceEvent>,
    stop: Arc<AtomicBool>,
}

impl Ctx {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn status(&self, text: impl Into<String>, connected: bool) {
        let _ = self.tx.send(SourceEvent::Status {
            text: text.into(),
            connected,
        });
    }

    /// False once the application has dropped the receiver.
    fn message(&self, msg: ServerMessage) -> bool {
        self.tx.send(SourceEvent::Message(Box::new(msg))).is_ok()
    }

    /// Sleeps in short steps so a stop request is noticed quickly.
    fn sleep(&self, duration: Duration) {
        let until = Instant::now() + duration;
        while !self.stopped() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }
}

pub fn spawn(spec: SourceSpec) -> Source {
    let (tx, events) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Ctx {
        tx,
        stop: stop.clone(),
    };
    std::thread::spawn(move || match spec {
        SourceSpec::Bridge { address, token } => run_bridge(&ctx, &address, &token),
        SourceSpec::Demo { count } => run_demo(&ctx, count),
        SourceSpec::Replay { path } => run_replay(&ctx, &path),
    });
    Source { events, stop }
}

const RETRY_DELAY: Duration = Duration::from_secs(2);

fn run_bridge(ctx: &Ctx, address: &str, token: &str) {
    while !ctx.stopped() {
        ctx.status(format!("Connecting to {address}…"), false);
        let outcome = bridge_session(ctx, address, token);
        if ctx.stopped() {
            break;
        }
        ctx.status(format!("{address}: {outcome}. Retrying…"), false);
        ctx.sleep(RETRY_DELAY);
    }
}

/// Runs one connection and returns why it ended.
fn bridge_session(ctx: &Ctx, address: &str, token: &str) -> String {
    let addrs = match address.to_socket_addrs() {
        Ok(addrs) => addrs.collect::<Vec<_>>(),
        Err(e) => return format!("invalid address ({e})"),
    };
    let mut stream = None;
    let mut last_error = "no address found".to_owned();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last_error = e.to_string(),
        }
    }
    let Some(mut stream) = stream else {
        return format!("cannot connect ({last_error})");
    };
    let _ = stream.set_nodelay(true);

    let hello = ClientMessage::Hello(ClientHello {
        protocol: PROTOCOL_VERSION,
        client: concat!("situscope/", env!("CARGO_PKG_VERSION")).into(),
        token: token.to_owned(),
    });
    if let Err(e) = writeln!(stream, "{}", situ_proto::encode(&hello)) {
        return format!("send failed ({e})");
    }
    // A short timeout lets the loop notice a stop request while idle.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let mut reader = BufReader::new(stream);
    // Bytes, not String: a timeout may split a multi-byte character.
    let mut line = Vec::new();
    let mut greeted = false;

    while !ctx.stopped() {
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return "connection closed".into(),
            Ok(_) if line.last() != Some(&b'\n') => return "connection closed".into(),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return format!("connection lost ({e})"),
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if !text.is_empty() {
            match situ_proto::decode_server(text) {
                Ok(ServerMessage::Error(e)) => return format!("refused: {}", e.message),
                Ok(ServerMessage::Hello(h)) if h.protocol != PROTOCOL_VERSION => {
                    return format!(
                        "bridge speaks protocol {}, this build speaks {PROTOCOL_VERSION}",
                        h.protocol
                    );
                }
                Ok(msg) => {
                    if let ServerMessage::Hello(h) = &msg {
                        greeted = true;
                        ctx.status(format!("Connected to {address} ({})", h.source), true);
                    }
                    // Nothing is valid before the bridge has introduced itself.
                    if greeted && !ctx.message(msg) {
                        return "stopped".into();
                    }
                }
                // One bad line should not cost the session.
                Err(_) => {}
            }
        }
        line.clear();
    }
    "stopped".into()
}

fn run_demo(ctx: &Ctx, count: usize) {
    let mut generator = Generator::new(1, count);
    ctx.status("Demo traffic", true);
    ctx.message(Generator::hello());
    for msg in generator.snapshot() {
        ctx.message(msg);
    }
    while !ctx.stopped() {
        ctx.sleep(Duration::from_secs(1));
        for msg in generator.step(1.0) {
            if !ctx.message(msg) {
                return;
            }
        }
    }
}

fn run_replay(ctx: &Ctx, path: &std::path::Path) {
    let name = path.display();
    let recording =
        std::fs::File::open(path).and_then(|f| situ_sim::read_recording(BufReader::new(f)));
    let recording = match recording {
        Ok(r) if r.is_empty() => {
            ctx.status(format!("{name}: recording is empty"), false);
            return;
        }
        Ok(r) => r,
        Err(e) => {
            ctx.status(format!("{name}: {e}"), false);
            return;
        }
    };
    while !ctx.stopped() {
        ctx.status(format!("Replaying {name}"), true);
        let begin = Instant::now();
        for rec in &recording {
            let due = Duration::from_secs_f64(rec.t.max(0.0));
            ctx.sleep(due.saturating_sub(begin.elapsed()));
            if ctx.stopped() || !ctx.message(rec.msg.clone()) {
                return;
            }
        }
        ctx.sleep(Duration::from_secs(2));
    }
}
