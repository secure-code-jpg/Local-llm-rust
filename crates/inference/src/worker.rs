#[path = "decode.rs"]
mod decode;
use decode::{Decoder, Output};
use engine_sys::Engine;
use local_llm_core::{
    Command,
    cpu::{Attempt, LoadError, Placement, Reply, ToWorker},
    wire,
};
use sandbox::{Result, Role};
use std::{
    io,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use storage::{Binding, artifact};

pub fn start(role: Role) -> ExitCode {
    if run(role).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run(role: Role) -> Result<()> {
    sandbox::enter(role)?;
    sandbox::context(role)?;
    let mut out = Output {
        generation: None,
        buf: vec![0; wire::CONTROL + 4],
    };
    #[cfg(target_arch = "x86_64")]
    if !(is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("f16c")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("bmi2"))
    {
        out.write(Reply::LoadFailed(LoadError::Cpu))?;
        return Err("CPU unavailable");
    }
    let mut input = vec![0; wire::PROMPT];
    let binding: Binding = wire::read(io::stdin().lock(), &mut input).map_err(|_| "binding")?;
    let attempt: Attempt = wire::read(io::stdin().lock(), &mut input).map_err(|_| "attempt")?;
    if (role == Role::Cpu) != (attempt == Attempt::Cpu) {
        return Err("wrong worker role");
    }
    let Ok(file) = binding.open() else {
        out.write(Reply::LoadFailed(LoadError::Mount))?;
        return Err("unverified mount");
    };
    let generation = binding.generation;
    let model = artifact(binding.model);
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    // Read Stop while the owner is inside a native graph. The supervisor
    // permits a single turn and only sends a new Run after Done.
    std::thread::spawn(move || {
        let mut active = None;
        let mut pipe = io::stdin().lock();
        while let Ok(ToWorker(req)) = wire::read(&mut pipe, &mut input) {
            match req.command {
                Command::Run {
                    generation: g,
                    turn,
                    prompt,
                } if g == generation => {
                    active = Some(turn);
                    cancel.store(false, Ordering::Relaxed);
                    if tx.try_send((turn, prompt, req.history, req.query)).is_err() {
                        break;
                    }
                }
                Command::Stop {
                    generation: g,
                    turn,
                } if g == generation && active == Some(turn) => {
                    cancel.store(true, Ordering::Relaxed);
                }
                _ => break,
            }
        }
        cancel.store(true, Ordering::Relaxed);
    });
    let engine = match Engine::load(
        &file,
        model.context_tokens,
        &stop,
        attempt.limit(),
        |count| out.write(Reply::Planned(count)),
    ) {
        Ok(engine) => engine,
        Err(reason) => {
            out.write(Reply::LoadFailed(reason))?;
            return Err("model load failed");
        }
    };
    let (gpu_layers, layers) = engine.placement();
    let mut decoder = Decoder::new(engine, &stop, binding.model, out)?;
    decoder.out.write(Reply::Ready(Placement {
        gpu_layers,
        layers,
        context: model.context_tokens,
    }))?;
    for (turn, question, history, query) in rx {
        decoder.respond(turn, &question, &history, query)?;
    }
    Ok(())
}
