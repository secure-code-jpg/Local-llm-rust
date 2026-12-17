use super::{Duration, Effects, Fault, Id, Model, Timer};
use serde::{Deserialize, Serialize};

/// Constructed by trusted policy code, never decoded from a child. The model
/// identifies an immutable catalog entry. The endpoint identifies an immutable
/// validated settings snapshot, never a lookup of the latest settings.
#[derive(Debug, PartialEq, Eq)]
pub enum Review {
    Download {
        model: Model,
        offset: u64,
    },
    Search {
        endpoint_revision: u64,
        query: String,
    },
}

impl Review {
    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Download { .. } => true,
            Self::Search { query, .. } => {
                query.len() <= 512 && !query.trim().is_empty() && !query.contains(char::is_control)
            }
        }
    }

    pub(super) fn is_search(&self) -> bool {
        matches!(self, Self::Search { .. })
    }

    fn purpose(&self) -> Purpose {
        match self {
            Self::Search { .. } => Purpose::Search,
            Self::Download { model, .. } => Purpose::Download(*model),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Search,
    Download(Model),
}

#[derive(Serialize, Deserialize)]
pub enum Transfer {
    Complete,
    Failed,
}

/// Consumed at approval. The adapter must dispatch immediately or discard.
#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub id: Id,
    pub review: Review,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NetworkCommand {
    Start(Job),
    Terminate(Id),
}

struct Helper {
    timer: Timer,
    purpose: Purpose,
    terminating: bool,
}

#[derive(Default)]
pub(super) struct Network {
    permitted: bool,
    locked: bool,
    preview: Option<Job>,
    helper: Option<Helper>,
}

impl Network {
    pub fn new(permitted: bool) -> Self {
        Self {
            permitted,
            ..Self::default()
        }
    }

    pub fn timer(&self) -> Option<Timer> {
        self.helper
            .as_ref()
            .filter(|h| !h.terminating)
            .map(|h| h.timer)
    }

    pub fn busy(&self) -> bool {
        self.helper.is_some()
    }

    pub fn searching(&self) -> bool {
        self.helper
            .as_ref()
            .is_some_and(|h| h.purpose == Purpose::Search && !h.terminating)
    }

    pub fn downloading(&self, model: Model) -> bool {
        self.helper
            .as_ref()
            .is_some_and(|h| h.purpose == Purpose::Download(model))
    }

    pub fn discard_review(&mut self) {
        self.preview = None;
    }

    pub fn review(&mut self, id: Id, review: Review) -> Result<(), Fault> {
        if !self.permitted || self.locked {
            return Err(Fault::Invalid);
        }
        if self.busy() {
            return Err(Fault::Busy);
        }
        self.preview = Some(Job { id, review });
        Ok(())
    }

    pub fn approve(&mut self, id: Id, now: Duration, out: &mut Effects<'_>) -> Result<(), Fault> {
        // Every policy change drops the review, even if the user unlocks again.
        let Some(job) = self.preview.take_if(|job| job.id == id) else {
            return Ok(());
        };
        let purpose = job.review.purpose();
        let timeout = match purpose {
            Purpose::Search => Duration::from_secs(15),
            Purpose::Download(_) => Duration::from_secs(7200),
        };
        let at = now.checked_add(timeout).ok_or(Fault::Exhausted)?;
        self.helper = Some(Helper {
            timer: Timer {
                owner: id,
                serial: id,
                at,
            },
            purpose,
            terminating: false,
        });
        out.network = Some(NetworkCommand::Start(job));
        Ok(())
    }

    pub fn cancel(&mut self, id: Id, out: &mut Effects<'_>) {
        self.preview.take_if(|job| job.id == id);
        if self.timer().is_some_and(|timer| timer.owner == id) {
            self.terminate(out);
        }
    }

    fn terminate(&mut self, out: &mut Effects<'_>) {
        if let Some(helper) = &mut self.helper
            && !helper.terminating
        {
            helper.terminating = true;
            out.network = Some(NetworkCommand::Terminate(helper.timer.owner));
        }
    }

    fn revoke(&mut self, purpose: Purpose, out: &mut Effects<'_>) {
        self.preview.take_if(|job| job.review.purpose() == purpose);
        if self.helper.as_ref().is_some_and(|h| h.purpose == purpose) {
            self.terminate(out);
        }
    }

    pub fn cancel_search(&mut self, out: &mut Effects<'_>) {
        self.revoke(Purpose::Search, out);
    }

    pub fn delete(&mut self, model: Model, out: &mut Effects<'_>) {
        self.revoke(Purpose::Download(model), out);
    }

    pub fn lock(&mut self, locked: bool, out: &mut Effects<'_>) {
        self.locked = locked;
        if locked {
            self.discard_review();
            self.terminate(out);
        }
    }

    pub fn report(&mut self, id: Id, report: Transfer, now: Duration, out: &mut Effects<'_>) {
        let Some(timer) = self.timer().filter(|t| t.owner == id) else {
            return;
        };
        self.terminate(out);
        if now >= timer.at {
            out.fault = Some(Fault::Expired);
        } else if matches!(report, Transfer::Failed) {
            out.fault = Some(Fault::TransferFailed);
        }
    }

    pub fn exited(&mut self, id: Id, out: &mut Effects<'_>) {
        if let Some(helper) = self.helper.take_if(|h| h.timer.owner == id)
            && !helper.terminating
        {
            out.fault = Some(Fault::TransferFailed);
        }
    }
}
