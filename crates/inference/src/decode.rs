use engine_sys::{Engine, Token};
use inference::{Visible, prompt, reusable};
use local_llm_core::{
    Id, Model,
    cpu::{ANSWER, Finish, Notice, Reply, Timing, send},
};
use sandbox::Result;
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use storage::Artifact;

pub(super) struct Output {
    pub generation: Option<Id>,
    pub buf: Vec<u8>,
}
impl Output {
    pub fn write(&mut self, msg: Reply<&str>) -> Result<()> {
        let mut stdout = io::stdout().lock();
        if let Some(g) = self.generation {
            send(&mut stdout, &Notice::Worker(g, msg), &mut self.buf)
        } else {
            send(&mut stdout, &msg, &mut self.buf)
        }
        .map_err(|_| "output")
    }
}

pub(super) struct Decoder<'a> {
    engine: Engine<'a>,
    stop: &'a AtomicBool,
    model: &'static Artifact,
    tokens: Vec<Token>,
    // At most one context of token IDs, never a second copy of the KV state.
    prior: Option<Vec<Token>>,
    timing: Timing,
    pub out: Output,
}

impl<'a> Decoder<'a> {
    pub fn new(engine: Engine<'a>, stop: &'a AtomicBool, id: Model, out: Output) -> Result<Self> {
        let model = storage::artifact(id);
        let budget = model
            .context_tokens
            .checked_sub(model.max_new_tokens)
            .ok_or("budget")?;
        Ok(Self {
            engine,
            model,
            stop,
            tokens: vec![Token::default(); budget as usize],
            prior: (id != Model::Search).then(|| Vec::with_capacity(model.context_tokens as usize)),
            timing: Timing::default(),
            out,
        })
    }
    pub fn respond(
        &mut self,
        turn: Id,
        question: &str,
        history: &[(String, String)],
        query: bool,
    ) -> Result<()> {
        let outcome = self.run(turn, question, history, query);
        let reason = if self.stop.load(Ordering::Relaxed) {
            Finish::Stopped
        } else {
            outcome?
        };
        if reason != Finish::Complete
            && let Some(prior) = &mut self.prior
        {
            prior.clear();
        }
        self.out.write(Reply::Done(turn, reason, self.timing))
    }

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
