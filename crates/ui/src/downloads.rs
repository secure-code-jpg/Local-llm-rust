//! Model management uses the same bounded UI writer as CPU commands.
use eframe::egui::{Button, Ui};
use local_llm_core::{
    cpu::Client,
    downloads::{DownloadHost, Failure, Local, MODELS, Problem, Request, Status},
};
use std::sync::mpsc::SyncSender;

pub const NAMES: [&str; 4] = ["Fast", "Search", "Medium", "Large"];

pub struct Downloads {
    tx: SyncSender<Client>,
    pub status: Status,
    pending: bool,
    confirm_delete: Option<usize>,
}

impl Downloads {
    pub fn new(tx: SyncSender<Client>) -> Self {
        Self {
            tx,
            status: Status::default(),
            pending: false,
            confirm_delete: None,
        }
    }

    pub fn installed(&self, i: usize) -> bool {
        matches!(self.status.files[i], Local::Present | Local::Verified)
    }

    pub fn refresh(&mut self, value: Status) {
        if self.status.revision != value.revision {
            self.pending = false;
            self.confirm_delete = None;
        }
        self.status = value;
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
        if self.tx.try_send(Client::Models(action)).is_err() {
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
                ui.label(format!(
                    "{} · {} → {}",
                    NAMES[i],
                    DownloadHost::Hub.domain(),
                    DownloadHost::Delivery.domain()
                ));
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
                Problem::Helper => "The isolated downloader stopped before replying.",
                Problem::Download(Failure::Dns(host)) => {
                    ui.label(format!(
                        "DNS lookup failed for {}. Check your DNS or VPN settings.",
                        host.domain()
                    ));
                    return;
                }
                Problem::Download(Failure::Blocked(host)) => {
                    ui.label(format!(
                        "DNS returned a private or reserved address for {}. Check DNS filtering.",
                        host.domain()
                    ));
                    return;
                }
                Problem::Download(Failure::Connect) => "Could not connect to the model server.",
                Problem::Download(Failure::Tls) => "Could not establish a secure TLS connection.",
                Problem::Download(Failure::Redirect) => {
                    "The model server sent an unapproved redirect."
                }
                Problem::Download(Failure::Http(429)) => "Too many requests. Try again later.",
                Problem::Download(Failure::Http(code)) => {
                    ui.label(format!("The model server returned HTTP {code}."));
                    return;
                }
                Problem::Download(Failure::Response) => {
                    "Unexpected model size, encoding or range. Restart the download."
                }
                Problem::Network => "Download interrupted. Resume or try again.",
                Problem::Timeout | Problem::Download(Failure::Timeout) => {
                    "Transfer timed out. Resume or try again."
                }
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
