//! Companion worker. Only the verified weight mount, NPU and two pipes
//! are available here. No model path or executable is accepted from IPC.
#![forbid(unsafe_code)]
mod decode;
use decode::{Decoder, Output};
use engine_sys::Engine;
use local_llm_core::{
    BACKGROUND_IDLE, Command, Id, Model,
    cpu::{Client, LoadError, Notice, Placement, Reply, Request, send},
    wire,
};
use sandbox::{Result, Role};
use std::{
    io,
    os::unix::fs::FileTypeExt,
    path::Path,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn tell(message: Notice) -> Result<()> {
    send(&mut io::stdout().lock(), &message, &mut [0; 1024]).map_err(|_| "client")
}

fn load(
    model: Model,
    generation: Id,
    stop: &AtomicBool,
) -> std::result::Result<Decoder<'_>, LoadError> {
    let weights = storage::verified_npu_model(model, || stop.load(Ordering::Relaxed))
        .map_err(|_| LoadError::Verification)?;
    let context = storage::artifact(model).context_tokens;
    let engine = Engine::load_npu(&weights, context, stop)?;
    let (gpu_layers, layers) = engine.placement();
    let out = Output {
        generation: Some(generation),
        buf: vec![0; wire::CONTROL + 4],
    };
    let mut decoder = Decoder::new(engine, stop, model, out).map_err(|_| LoadError::Context)?;
    decoder
        .out
        .write(Reply::Ready(Placement {
            gpu_layers,
            layers,
            context,
        }))
        .map_err(|_| LoadError::Worker)?;
    Ok(decoder)
}

fn read(stop: Arc<AtomicBool>, tx: mpsc::SyncSender<Client>) {
    let mut buf = vec![0; wire::PROMPT];
    let mut input = io::stdin().lock();
    let mut active = None;
    while let Ok(msg) = wire::read::<Client>(&mut input, &mut buf) {
        match &msg {
            Client::Cpu(req) if !req.query && !req.vulkan => match req.command {
                Command::Run {
                    generation, turn, ..
                } => {
                    active = Some((generation, turn));
                    stop.store(false, Ordering::Relaxed);
                }
                Command::Stop { generation, turn } if active == Some((generation, turn)) => {
                    stop.store(true, Ordering::Relaxed);
                    continue;
                }
                Command::Load { .. } => stop.store(false, Ordering::Relaxed),
                Command::Shutdown(_) => stop.store(true, Ordering::Relaxed),
                _ => break,
            },
            Client::Background(..) => (),
            _ => break,
        }
        if tx.send(msg).is_err() {
            break;
        }
    }
    stop.store(true, Ordering::Relaxed);
}

fn run() -> Result<()> {
    // The CPU role installs the same offline seccomp filter. The companion
    // uses bubblewrap mounts, never the Flatpak GPU or network profiles.
    sandbox::enter(Role::Cpu)?;
    if !Path::new("/dev/accel/accel0")
        .metadata()
        .is_ok_and(|m| m.file_type().is_char_device())
        || [
            "/home",
            "/input",
            "/results",
            "/dev/dri",
            "/run/dbus",
            "/.flatpak-info",
        ]
        .iter()
        .any(|p| Path::new(p).try_exists().unwrap_or(true))
        || std::env::var("GGML_OPENVINO_DEVICE").as_deref() != Ok("NPU")
    {
        return Err("profile");
    }
    let model = match std::env::args().nth(1).as_deref() {
        Some("check") => {
            thread::spawn(|| {
                thread::sleep(Duration::from_secs(60));
                std::process::exit(1);
            });
            return Engine::check_npu();
        }
        Some("fast") => Model::Fast,
        Some("medium") => Model::Medium,
        _ => return Err("preset"),
    };
    tell(Notice::Npu(model))?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let (tx, rx) = mpsc::sync_channel(4);
    thread::spawn(move || read(cancel, tx));
    // A native compiler or driver hang must never pin a session forever.
    let (arm, timers) = mpsc::sync_channel::<bool>(1);
    thread::spawn(move || {
        while let Ok(true) = timers.recv() {
            if !matches!(timers.recv_timeout(Duration::from_secs(600)), Ok(false)) {
                std::process::exit(1);
            }
        }
    });
    let mut session: Option<(Id, Decoder<'_>)> = None;
    let mut background = false;
    loop {
        let msg = if background && let Some((generation, _)) = session.as_ref() {
            match rx.recv_timeout(BACKGROUND_IDLE) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let g = *generation;
                    session = None;
                    tell(Notice::IdleExpired(g))?;
                    tell(Notice::Exited(g, None))?;
                    continue;
                }
            }
        } else {
            let Ok(m) = rx.recv() else { return Ok(()) };
            m
        };
        match msg {
            Client::Cpu(Request {
                command:
                    Command::Load {
                        generation,
                        model: wanted,
                    },
                ..
            }) if session.is_none() && wanted == model => {
                background = false;
                arm.send(true).map_err(|_| "deadline")?;
                match load(model, generation, &stop) {
                    Ok(engine) => session = Some((generation, engine)),
                    Err(reason) => tell(Notice::Exited(generation, Some(reason)))?,
                }
                arm.send(false).map_err(|_| "deadline")?;
            }
            Client::Background(g, hidden) if session.as_ref().is_some_and(|s| s.0 == g) => {
                background = hidden
            }
            Client::Cpu(Request {
                command:
                    Command::Run {
                        generation,
                        turn,
                        prompt,
                    },
                history,
                ..
            }) => {
                if let Some((g, decoder)) = &mut session
                    && *g == generation
                {
                    arm.send(true).map_err(|_| "deadline")?;
                    decoder.respond(turn, &prompt, &history, false)?;
                    arm.send(false).map_err(|_| "deadline")?;
                }
            }
            Client::Cpu(Request {
                command: Command::Shutdown(id),
                ..
            }) if session.as_ref().is_some_and(|s| s.0 == id) => {
                session = None;
                tell(Notice::Exited(id, None))?;
            }
            // Late focus or shutdown after a failed load or idle eviction.
            Client::Background(..)
            | Client::Cpu(Request {
                command: Command::Shutdown(_),
                ..
            }) => (),
            _ => return Err("unexpected request"),
        }
    }
}
