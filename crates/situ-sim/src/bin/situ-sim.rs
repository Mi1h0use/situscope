//! Serves synthetic or recorded traffic over the bridge protocol.

use std::net::TcpListener;
use std::time::{Duration, Instant};

use std::sync::mpsc::RecvTimeoutError;

use situ_proto::{CommandResult, Recorded, ServerMessage, DEFAULT_PORT};
use situ_sim::server::{Broadcaster, Incoming};
use situ_sim::Generator;

const USAGE: &str = "\
situ-sim: stand-in for the EuroScope bridge

USAGE:
    situ-sim [OPTIONS]

OPTIONS:
    --port <PORT>        TCP port to listen on [default: 47810]
    --bind <ADDR>        Address to bind [default: 127.0.0.1]
    --count <N>          Number of synthetic aircraft [default: 60]
    --seed <N>           Seed for the synthetic traffic [default: 1]
    --interval <SECS>    Seconds between position updates [default: 1]
    --replay <FILE>      Replay a recording instead of generating traffic
    --record <FILE>      Also write everything sent to a recording file
    -h, --help           Print this help
";

fn main() {
    if let Err(e) = run() {
        eprintln!("situ-sim: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut port = DEFAULT_PORT;
    let mut bind = "127.0.0.1".to_owned();
    let mut count = 60usize;
    let mut seed = 1u64;
    let mut interval = 1.0f64;
    let mut replay = None;
    let mut record = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--port" => port = value("--port")?.parse().map_err(|_| "invalid --port")?,
            "--bind" => bind = value("--bind")?,
            "--count" => count = value("--count")?.parse().map_err(|_| "invalid --count")?,
            "--seed" => seed = value("--seed")?.parse().map_err(|_| "invalid --seed")?,
            "--interval" => {
                interval = value("--interval")?
                    .parse()
                    .map_err(|_| "invalid --interval")?;
                if interval.is_nan() || interval <= 0.0 {
                    return Err("--interval must be positive".into());
                }
            }
            "--replay" => replay = Some(value("--replay")?),
            "--record" => record = Some(value("--record")?),
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }

    let listener =
        TcpListener::bind((bind.as_str(), port)).map_err(|e| format!("bind {bind}:{port}: {e}"))?;
    let hello = if replay.is_some() {
        Generator::read_only_hello()
    } else {
        Generator::hello()
    };
    let (server, commands) = Broadcaster::start(listener, &hello);
    eprintln!("situ-sim: listening on {bind}:{port}");

    let mut recorder = match record {
        Some(path) => Some(std::io::BufWriter::new(
            std::fs::File::create(&path).map_err(|e| format!("{path}: {e}"))?,
        )),
        None => None,
    };
    let start = Instant::now();
    let mut emit = |msg: &ServerMessage| -> Result<(), String> {
        server.publish(msg);
        if let Some(w) = recorder.as_mut() {
            use std::io::Write;
            let rec = Recorded {
                t: start.elapsed().as_secs_f64(),
                msg: msg.clone(),
            };
            writeln!(w, "{}", situ_proto::encode(&rec)).map_err(|e| e.to_string())?;
            w.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    };

    if let Some(path) = replay {
        let refuser = server.clone();
        std::thread::spawn(move || {
            for Incoming { client, command } in commands {
                if let Some(id) = command.id() {
                    refuser.reply(client, refused(id, "a replay cannot take commands"));
                }
            }
        });
        let file = std::fs::File::open(&path).map_err(|e| format!("{path}: {e}"))?;
        let recs = situ_sim::read_recording(std::io::BufReader::new(file))
            .map_err(|e| format!("{path}: {e}"))?;
        if recs.is_empty() {
            return Err(format!("{path}: recording is empty"));
        }
        eprintln!("situ-sim: replaying {} messages in a loop", recs.len());
        loop {
            let begin = Instant::now();
            for rec in &recs {
                let due = Duration::from_secs_f64(rec.t.max(0.0));
                if let Some(wait) = due.checked_sub(begin.elapsed()) {
                    std::thread::sleep(wait);
                }
                emit(&rec.msg)?;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    let mut generator = Generator::new(seed, count);
    for msg in generator.snapshot() {
        emit(&msg)?;
    }
    eprintln!(
        "situ-sim: {} aircraft, update every {interval}s",
        generator.len()
    );
    let mut next = Instant::now() + Duration::from_secs_f64(interval);
    loop {
        match commands.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Incoming { client, command }) => {
                let Some(id) = command.id() else {
                    continue;
                };
                let (outcome, updates) = generator.apply(&command);
                for msg in &updates {
                    emit(msg)?;
                }
                server.reply(
                    client,
                    match outcome {
                        Ok(()) => CommandResult {
                            id,
                            ok: true,
                            message: String::new(),
                        },
                        Err(e) => refused(id, &e),
                    },
                );
            }
            Err(RecvTimeoutError::Timeout) => {
                next += Duration::from_secs_f64(interval);
                for msg in generator.step(interval) {
                    emit(&msg)?;
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Err("listener stopped".into()),
        }
    }
}

fn refused(id: u64, why: &str) -> CommandResult {
    CommandResult {
        id,
        ok: false,
        message: why.to_owned(),
    }
}
