//! While Lucy is idle, authorize one isolated transfer. The inference pipe
//! cannot submit, edit or repeat a request. No helper survives a completed job.
use super::{End, Session, Signal};
use local_llm_core::{
    Action, Event, Id, NetworkCommand, Review, Transfer,
    cpu::{Attempt, Notice, send},
    downloads::{JOB_FRAME, Operation, Request},
    search::{Failure, Outcome, Report, Spec, TIMEOUT},
    wire::{self, Message},
};
use sandbox::{Result, Role};
use std::{
    io::{self, Read},
    sync::{atomic::Ordering, mpsc::RecvTimeoutError},
    time::{Duration, Instant},
};

impl Session<'_> {
    pub(super) fn search(
        &mut self,
        generation: Id,
        attempt: Attempt,
        serial: u64,
        spec: Spec,
    ) -> Result<Option<End>> {
        let reply = |session: &Self, outcome: Outcome| {
            session
                .output
                .try_send(Notice::Search(serial, outcome))
                .map_err(|_| "UI stalled")
        };
        let Ok(id) = self.core.review(Review::Search(spec)) else {
            reply(self, Err(Failure::Offline))?;
            return Ok(None);
        };
        if self.approved_search.load(Ordering::Acquire) != serial {
            let _ = self.core.apply(Duration::ZERO, Action::Cancel(id));
            reply(self, Err(Failure::Cancelled))?;
            return Ok(None);
        }
        let start = Instant::now();
        let Some(NetworkCommand::Start(job)) =
            self.core.apply(Duration::ZERO, Action::Approve(id)).network
        else {
            return Err("search revoked");
        };
        let Review::Search(spec) = job.review else {
            return Err("wrong transfer");
        };
        let (input, mut approval) = io::pipe().map_err(|_| "search input")?;
        let (mut reader, output) = io::pipe().map_err(|_| "search output")?;
        let exit_pipe = reader.try_clone().map_err(|_| "search exit")?;
        let (diagnostics, sink) = io::pipe().map_err(|_| "search diagnostics")?;
        drop(diagnostics);
        let pid = self
            .portal
            .spawn(Role::Transfer, input, output, sink, None)?;
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let report = wire::read::<Report>(&mut reader, &mut [0; Report::MAX]);
            let outcome = match report {
                Ok(Report(owner, value))
                    if owner == id && matches!(reader.read(&mut [0]), Ok(0)) =>
                {
                    value
                }
                _ => Err(Failure::Network),
            };
            let _ = tx.send(Signal::SearchResult(id, outcome));
        });
        // Spawn may have blocked. Recheck revocation before exposing any text.
        let mut end = None;
        let mut outcome = if self.approved_search.load(Ordering::Acquire) != serial {
            Err(Failure::Cancelled)
        } else if start.elapsed() >= TIMEOUT {
            Err(Failure::Timeout)
        } else if send(
            &mut approval,
            &Operation::Search(id, spec),
            &mut [0; JOB_FRAME],
        )
        .is_err()
        {
            Err(Failure::Network)
        } else {
            drop(approval);
            loop {
                let Some(left) = TIMEOUT.checked_sub(start.elapsed()) else {
                    break Err(Failure::Timeout);
                };
                match self.events.recv_timeout(left) {
                    Ok(Signal::SearchResult(owner, result)) if owner == id => break result,
                    Ok(Signal::CancelSearch(key)) if key == serial => {
                        break Err(Failure::Cancelled);
                    }
                    Ok(Signal::Ui(Request::Lock(locked))) => {
                        self.lock(locked);
                        if locked {
                            break Err(Failure::Cancelled);
                        }
                    }
                    Ok(Signal::Background(g, hidden)) if g == generation => {
                        self.background = hidden
                    }
                    Ok(Signal::Lost(g, a)) if (g, a) == (generation, attempt) => {
                        end = Some(End::Failed);
                        break Err(Failure::Cancelled);
                    }
                    Ok(Signal::Closed) => {
                        end = Some(End::Quit);
                        break Err(Failure::Cancelled);
                    }
                    Ok(
                        Signal::Wake
                        | Signal::SearchResult(..)
                        | Signal::Lost(..)
                        | Signal::CancelSearch(_),
                    ) => (),
                    Err(RecvTimeoutError::Timeout) => break Err(Failure::Timeout),
                    _ => {
                        end = Some(End::Invalid);
                        break Err(Failure::Cancelled);
                    }
                }
            }
        };
        if matches!(
            outcome,
            Err(Failure::Cancelled | Failure::Timeout | Failure::Network)
        ) {
            let _ = self.core.apply(start.elapsed(), Action::Cancel(id));
            self.portal.terminate(pid)?;
        }
        let status = self.portal.reap_inference(pid, &exit_pipe)?;
        let report = if outcome.is_ok() {
            Transfer::Complete
        } else {
            Transfer::Failed
        };
        let _ = self
            .core
            .apply(start.elapsed(), Event::Transfer(id, report));
        let _ = self.core.apply(start.elapsed(), Event::HelperExited(id));
        if self.approved_search.load(Ordering::Acquire) != serial {
            outcome = Err(Failure::Cancelled);
        } else if start.elapsed() >= TIMEOUT {
            outcome = Err(Failure::Timeout);
        } else if status != 0 && outcome.is_ok() {
            outcome = Err(Failure::Network);
        }
        if end.is_none() {
            reply(self, outcome)?;
        }
        Ok(end)
    }
}
