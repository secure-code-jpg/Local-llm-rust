//! One Lucy turn permits one search and a bounded read of its results.
//! The first process must exit before a fresh worker can receive those URLs.
use super::{End, Session, Signal};
use local_llm_core::{
    Action, Event, Id, NetworkCommand, Review, Transfer,
    cpu::{Attempt, Notice, send},
    downloads::{JOB_FRAME, Operation, Request},
    search::{self, Failure, Outcome, Report, Source, Spec, TIMEOUT, Targets},
    wire::{self, Message},
};
use sandbox::{Result, Role};
use std::{
    io::{self, Read},
    sync::{atomic::Ordering, mpsc::RecvTimeoutError},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Turn {
    generation: Id,
    attempt: Attempt,
    id: Id,
    serial: u64,
    start: Instant,
}

fn readable(hits: &[Source]) -> impl Iterator<Item = &Source> {
    hits.iter()
        .filter(|hit| search::article(&hit.url).is_some())
        .take(search::PAGES)
}

fn enrich(mut hits: Vec<Source>, pages: Outcome) -> Outcome {
    let pages = match pages {
        Ok(pages) => pages,
        // All page requests were blocked, unsupported or had no readable text.
        Err(Failure::Empty) => return Ok(hits),
        Err(error) => return Err(error),
    };
    // A reader can only supply text for an exact requested URL. Titles, order
    // and citation links always come from the initial search.
    for page in pages {
        if !page.read || !readable(&hits).any(|hit| hit.url == page.url) {
            return Err(Failure::Invalid);
        }
        let Some(hit) = hits.iter_mut().find(|h| h.url == page.url) else {
            return Err(Failure::Invalid);
        };
        hit.read = true;
        hit.snippet = page.snippet;
    }
    Ok(hits)
}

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
        if self.approvals.search.load(Ordering::Acquire) != serial {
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
        let turn = Turn {
            generation,
            attempt,
            id,
            serial,
            start,
        };
        let (result, mut end) = self.stage(turn, &Operation::Search(id, spec))?;
        let mut outcome = match result {
            Ok(hits) if hits.iter().any(|hit| hit.read) => Err(Failure::Invalid),
            Ok(hits) if readable(&hits).next().is_some() && end.is_none() => {
                let targets: Targets = {
                    let mut links = readable(&hits);
                    std::array::from_fn(|_| links.next().map(|hit| hit.url.clone()))
                };
                let (pages, reason) = self.stage(turn, &Operation::Read(id, targets))?;
                end = reason;
                enrich(hits, pages)
            }
            other => other,
        };
        let report = if outcome.is_ok() {
            Transfer::Complete
        } else {
            Transfer::Failed
        };
        let _ = self
            .core
            .apply(start.elapsed(), Event::Transfer(id, report));
        let _ = self.core.apply(start.elapsed(), Event::HelperExited(id));
        if self.approvals.search.load(Ordering::Acquire) != serial {
            outcome = Err(Failure::Cancelled);
        } else if start.elapsed() >= TIMEOUT {
            outcome = Err(Failure::Timeout);
        }
        if end.is_none() {
            reply(self, outcome)?;
        }
        Ok(end)
    }

    fn stage(&mut self, turn: Turn, operation: &Operation) -> Result<(Outcome, Option<End>)> {
        let Turn {
            generation,
            attempt,
            id,
            serial,
            start,
        } = turn;
        if self.approvals.search.load(Ordering::Acquire) != serial {
            return Ok((Err(Failure::Cancelled), None));
        }
        if start.elapsed() >= TIMEOUT {
            return Ok((Err(Failure::Timeout), None));
        }
        let (input, mut approval) = io::pipe().map_err(|_| "search input")?;
        let (mut reader, output) = io::pipe().map_err(|_| "search output")?;
        let exit_pipe = reader.try_clone().map_err(|_| "search exit")?;
        let pid = self.portal.spawn(
            Role::Transfer,
            input,
            output,
            crate::portal::silent()?,
            None,
        )?;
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
        let mut outcome = if self.approvals.search.load(Ordering::Acquire) != serial {
            Err(Failure::Cancelled)
        } else if start.elapsed() >= TIMEOUT {
            Err(Failure::Timeout)
        } else if send(&mut approval, operation, &mut [0; JOB_FRAME]).is_err() {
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
        let status = self.portal.reap_worker(pid, &exit_pipe)?;
        if self.approvals.search.load(Ordering::Acquire) != serial {
            outcome = Err(Failure::Cancelled);
        } else if start.elapsed() >= TIMEOUT {
            outcome = Err(Failure::Timeout);
        } else if status != 0 && outcome.is_ok() {
            outcome = Err(Failure::Network);
        }
        Ok((outcome, end))
    }
}

#[test]
fn reader_cannot_substitute_another_url_or_title() {
    let source = |url: &str, read| Source {
        title: if read { "Substitute" } else { "Original" }.into(),
        url: url.into(),
        snippet: if read { "Body" } else { "Excerpt" }.into(),
        read,
    };
    let candidates = || {
        vec![
            source("https://news.org/a", false),
            source("https://source.example/", false),
        ]
    };
    assert_eq!(readable(&candidates()).count(), 1);
    let merged = enrich(candidates(), Ok(vec![source("https://news.org/a", true)])).unwrap();
    assert!(merged[0].read && !merged[1].read);
    assert_eq!(merged[0].title, "Original");
    assert_eq!(merged[0].snippet, "Body");
    assert!(enrich(candidates(), Ok(vec![source("https://news.org/b", true)])).is_err());
    assert!(enrich(candidates(), Err(Failure::Cancelled)).is_err());
}
