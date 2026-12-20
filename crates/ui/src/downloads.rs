//! Only catalog selections and fixed-size snapshots cross the UI pipes.
//! Drain status even while hidden. The renderer never queues progress updates.
use crate::demo::{MODELS, NAMES};
use eframe::egui::{self, Button, Ui};
use local_llm_core::{
    downloads::{self, FRAME, Local, Problem, Request, Status},
    wire,
};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::{
    io,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub struct Downloads {
    latest: Arc<Mutex<Status>>,
    pub status: Status,
    pending: bool,
    confirm_delete: Option<usize>,
}

impl Downloads {
    pub fn connect(&self, ctx: egui::Context) -> io::Result<()> {
        let output = io::stdout();
        fcntl_setfl(&output, fcntl_getfl(&output)? | OFlags::NONBLOCK)?;
        let latest = self.latest.clone();
        std::thread::Builder::new().spawn(move || {
            let mut reader = io::stdin().lock();
            let mut scratch = [0; FRAME];
            while let Ok(value) = wire::read::<Status>(&mut reader, &mut scratch) {
                let Ok(mut snapshot) = latest.lock() else {
                    break;
                };
                *snapshot = value;
                drop(snapshot);
                ctx.request_repaint();
            }
            // No supervised session can continue after loss of the control pipe.
            std::process::exit(1);
        })?;
        Ok(())
    }

    pub fn refresh(&mut self) {
        if let Ok(value) = self.latest.lock() {
            if self.status.revision != value.revision {
                self.pending = false;
                self.confirm_delete = None;
            }
            self.status = *value;
        }
    }

    pub fn busy(&self) -> bool {
        self.pending || self.status.active.is_some()
    }

    pub fn dismiss(&mut self) -> bool {
        self.confirm_delete.take().is_some()
    }

    pub fn request(&mut self, action: Request) {
        if !matches!(action, Request::Lock(_)) {
            self.pending = true;
        }
        if downloads::send(io::stdout().lock(), &action).is_err() {
            std::process::exit(1);
        }
    }

    pub fn cancel(&mut self) {
        self.request(Request::Cancel {
            revision: self.status.revision,
        });
    }

    pub fn banner(&mut self, ui: &mut Ui) {
        if let Some(job) = self.status.active {
            let i = job.model as usize;
            let size = self.status.sizes[i];
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} · huggingface.co → us.aws.cdn.hf.co", NAMES[i]));
                if job.received == size {
                    ui.label("Verifying…");
                } else {
                    ui.label(format!(
                        "{:.1} / {:.1} MB",
                        job.received as f64 / 1e6,
                        size as f64 / 1e6
                    ));
                }
                if ui.button("Cancel").clicked() {
                    self.cancel();
                }
            });
        }
    }

    pub fn notice(&self, ui: &mut Ui, locked: bool) {
        if !self.status.permitted {
            ui.label("Local only · Flatpak networking is unavailable.");
        } else if locked {
            ui.label("Local only · Unlock downloads in Settings.");
        }
        if let Some(problem) = self.status.problem {
            ui.label(match problem {
                Problem::Offline => "Networking is disabled.",
                Problem::Cancelled => "Download cancelled.",
                Problem::DiskFull => "Not enough disk space. Free space and try again.",
                Problem::Storage => "Could not save the file. Check storage permissions.",
                Problem::Integrity => "File or validator mismatch. Restart the download.",
                Problem::Network => "Transfer failed. Check connectivity or restart the download.",
                Problem::Timeout => "Transfer timed out. Resume or try again.",
            });
        }
    }

    pub fn controls(&mut self, ui: &mut Ui, i: usize, locked: bool) {
        let model = MODELS[i];
        let revision = self.status.revision;
        let file = self.status.files[i];
        if self.status.active.is_some_and(|job| job.model == model) {
            return;
        }
        let enabled = !self.busy() && self.status.permitted && !locked;
        ui.horizontal_wrapped(|ui| {
            match file {
                Local::Absent | Local::Partial(_) => {
                    let (title, offset) = if let Local::Partial(n) = file {
                        ui.label(format!("{:.1} MB saved", n as f64 / 1e6));
                        ("Resume", n)
                    } else {
                        ("Download", 0)
                    };
                    if ui.add_enabled(enabled, Button::new(title)).clicked() {
                        self.request(Request::Download {
                            revision,
                            model,
                            offset,
                        });
                    }
                    if offset != 0 && ui.add_enabled(enabled, Button::new("Restart")).clicked() {
                        self.request(Request::Download {
                            revision,
                            model,
                            offset: 0,
                        });
                    }
                }
                Local::Present => {
                    ui.label("On disk · verification required before use");
                }
                Local::Verified => {
                    ui.label("SHA-256 verified");
                }
            }
            if file != Local::Absent && !self.busy() {
                if self.confirm_delete == Some(i) {
                    if ui.button("Confirm file deletion").clicked() {
                        self.request(Request::Delete { model, revision });
                        self.confirm_delete = None;
                    }
                    if ui.button("Keep").clicked() {
                        self.confirm_delete = None;
                    }
                } else if ui.button("Delete file").clicked() {
                    self.confirm_delete = Some(i);
                }
            }
        });
    }
}
