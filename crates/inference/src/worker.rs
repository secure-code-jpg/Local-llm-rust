use engine_sys::{Engine, Token};
use inference::{Visible, prompt, reusable};
use local_llm_core::{
    Command, Id, Model,
    cpu::{ANSWER, Attempt, Finish, LoadError, Placement, Reply, Timing, ToWorker, send},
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
    time::Instant,
};
use storage::{Artifact, Binding, artifact};

struct Output {
    buf: Vec<u8>,
}
impl Output {
    fn write(&mut self, msg: Reply<&str>) -> Result<()> {
        send(&mut io::stdout().lock(), &msg, &mut self.buf).map_err(|_| "output")
    }
}

struct Decoder<'a> {
    engine: Engine<'a>,
    stop: &'a AtomicBool,
    model: &'static Artifact,
    tokens: Vec<Token>,
    // At most one context of token IDs, never a second copy of the KV state.
    prior: Option<Vec<Token>>,
    timing: Timing,
    out: Output,
}

impl Decoder<'_> {
    fn run(
        &mut self,
        turn: Id,
        question: &str,
        history: &[(String, String)],
        query: bool,
    ) -> Result<Finish> {
        let start = Instant::now();
        self.timing = Timing::default();
        let (n, trimmed) = match prompt(
            &mut self.tokens,
            self.model.thinking,
            question,
            history,
            |text, buf| self.engine.tokenize(text, true, buf),
        ) {
            Ok(fit) => fit,
            Err(reason) => return Ok(reason),
        };
        if trimmed {
            self.out.write(Reply::Trimmed(turn))?;
        }
        let input = &self.tokens[..n];
        let mut cache = self.prior.as_mut();
        if (query || trimmed)
            && let Some(prior) = cache.take()
        {
            prior.clear();
        }
        let reused = match cache.as_deref() {
            Some(prior) if !history.is_empty() => reusable(prior, input, self.engine.position()),
            _ => 0,
        };
        if reused == 0 {
            self.engine.reset();
        }
        self.timing.input = n as u32;
        self.timing.reused = reused as u32;
        let suffix = &input[reused..];
        self.engine.decode(suffix)?;
        if let Some(prior) = &mut cache {
            prior.truncate(reused);
            prior.extend_from_slice(suffix);
        }
        let mut visible = Visible::new(self.model.thinking);
        let mut piece = [0u8; 4096];
        let mut remaining = ANSWER;
        let limit = if query {
            self.model
                .max_new_tokens
                .min(local_llm_core::research::QUERY_TOKENS)
        } else {
            self.model.max_new_tokens
        };
        for index in 0..limit {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(Finish::Stopped);
            }
            let Some((token, len)) = self.engine.sample(&mut piece)? else {
                return Ok(if visible.complete() {
                    Finish::Complete
                } else {
                    Finish::InvalidText
                });
            };
            let elapsed = start.elapsed().as_micros() as u64;
            if index == 0 {
                self.timing.first_us = elapsed;
            }
            self.timing.generated = index + 1;
            self.timing.decode_us = elapsed.saturating_sub(self.timing.first_us);
            let bytes = piece.get(..len).ok_or("piece overflow")?;
            let status = visible.push(bytes, |text| {
                remaining = remaining.checked_sub(text.len()).ok_or(Finish::Limit)?;
                self.out
                    .write(Reply::Text(turn, text))
                    .map_err(|_| Finish::Stopped)
            });
            if let Err(reason) = status {
                return Ok(reason);
            }
            if index + 1 < limit {
                self.engine.decode(&[token])?;
                if let Some(prior) = &mut cache {
                    prior.push(token);
                }
            }
        }
        Ok(Finish::Limit)
    }
}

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
    let budget = model
        .context_tokens
        .checked_sub(model.max_new_tokens)
        .ok_or("budget")?;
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
    let mut decoder = Decoder {
        engine,
        model,
        stop: &stop,
        tokens: vec![Token::default(); budget as usize],
        prior: (binding.model != Model::Search)
            .then(|| Vec::with_capacity(model.context_tokens as usize)),
        timing: Timing::default(),
        out,
    };
    decoder.out.write(Reply::Ready(Placement {
        gpu_layers,
        layers,
        context: model.context_tokens,
    }))?;
    for (turn, question, history, query) in rx {
        let outcome = decoder.run(turn, &question, &history, query);
        let reason = if stop.load(Ordering::Relaxed) {
            Finish::Stopped
        } else {
            outcome?
        };
        if reason != Finish::Complete
            && let Some(prior) = &mut decoder.prior
        {
            prior.clear();
        }
        decoder
            .out
            .write(Reply::Done(turn, reason, decoder.timing))?;
    }
    Ok(())
}
