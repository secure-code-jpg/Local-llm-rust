use crate::demo::{Install, LIMIT, MODELS, NAMES, Session};
use eframe::egui::{
    self, Button, Color32, Frame, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui,
};
use local_llm_core::Action;
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const MINT: Color32 = Color32::from_rgb(110, 229, 192);
const MUTED: Color32 = Color32::from_rgb(171, 191, 202);
const CARD: Color32 = Color32::from_rgb(32, 43, 52);
const INK: Color32 = Color32::from_rgb(17, 25, 32);
const MODELS_INFO: [(&str, &str, &str, &str); 4] = [
    (
        "Qwen3.5 0.8B",
        "unsloth",
        "533 MB",
        "Quick edits and short answers",
    ),
    (
        "Menlo Lucy 1.7B",
        "mradermacher",
        "1.11 GB",
        "Web search and summaries",
    ),
    ("Qwen3.5 4B", "unsloth", "2.74 GB", "Everyday chat and code"),
    ("Qwen3.5 9B", "unsloth", "5.68 GB", "Longer reasoning tasks"),
];
fn card() -> Frame {
    Frame::NONE.fill(CARD).corner_radius(10).inner_margin(14)
}
fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).strong().color(INK)).fill(MINT)
}
fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(13.0).color(MUTED));
}

struct Prefs {
    context: u32,
    output: u32,
    temperature: f32,
    threads: u32,
    cpu: bool,
    thinking: bool,
    history: bool,
    locked: bool,
    endpoint: String,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            context: 4096,
            output: 1024,
            temperature: 0.7,
            threads: 4,
            cpu: false,
            thinking: false,
            history: false,
            locked: false,
            endpoint: String::new(),
        }
    }
}

type Shared = Arc<(Mutex<Session>, Condvar)>;
pub struct App {
    session: Shared,
    start: Instant,
    tab: usize,
    selected: usize,
    draft: String,
    prefs: Prefs,
    confirm: Option<usize>,
    focus_editor: bool,
    last_focus: Option<bool>,
    title: &'static str,
}

impl App {
    pub fn new(ctx: egui::Context, inventory: [bool; 4]) -> Self {
        let session: Shared = Arc::default();
        let shared = session.clone();
        let start = Instant::now();
        if inventory.contains(&true) {
            crate::live::connect(session.clone(), ctx.clone(), start, inventory);
        }
        // A single sleeper owns all idle and simulated deadlines. No token queue, frame
        // polling or renderer dependency. Never call egui with the mutex held.
        std::thread::spawn(move || {
            let (lock, wake) = &*shared;
            let mut s = lock.lock().unwrap();
            while !s.closed {
                if let Some(deadline) = s.deadline() {
                    let now = start.elapsed();
                    if now >= deadline {
                        s.tick(now);
                        let visible = !s.background;
                        drop(s);
                        if visible {
                            ctx.request_repaint();
                        }
                        s = lock.lock().unwrap();
                    } else {
                        s = wake.wait_timeout(s, deadline - now).unwrap().0;
                    }
                } else {
                    s = wake.wait(s).unwrap();
                }
            }
        });
        Self {
            session,
            start,
            tab: 0,
            selected: if inventory[2] {
                2
            } else {
                inventory.iter().position(|&x| x).unwrap_or(2)
            },
            draft: String::new(),
            prefs: Prefs::default(),
            confirm: None,
            focus_editor: false,
            last_focus: None,
            title: "",
        }
    }
    fn navigate(&mut self, tab: usize) {
        self.tab = tab;
        self.confirm = None;
        self.focus_editor = tab == 0;
    }
    fn chat(&mut self, ui: &mut Ui, s: &mut Session, now: Duration) {
        ui.horizontal_wrapped(|ui| {
            for (i, label) in NAMES.iter().enumerate() {
                if ui
                    .add_enabled(!s.busy(), Button::new(*label).selected(self.selected == i))
                    .clicked()
                {
                    self.selected = i;
                }
            }
            if ui
                .add_enabled(!s.busy() && s.loaded.is_some(), Button::new("Unload now"))
                .clicked()
            {
                s.apply(Action::Unload, now);
            }
            if ui.add_enabled(!s.busy(), Button::new("New")).clicked() {
                if s.turns.is_empty() && self.draft.is_empty() {
                    self.focus_editor = true;
                } else {
                    self.confirm = Some(4);
                }
            }
            if ui
                .add_enabled(!s.busy() && !s.turns.is_empty(), Button::new("Delete chat"))
                .clicked()
            {
                self.confirm = Some(5);
            }
        });
        if self.confirm.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Discard this chat and draft?");
                if ui.button("Discard").clicked() {
                    s.clear();
                    self.draft.clear();
                    self.confirm = None;
                    self.focus_editor = true;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = None;
                }
            });
        }
        let ready = s.files[self.selected] == Install::Ready;
        egui::Panel::bottom("compose")
            .resizable(false)
            .frame(card())
            .show(ui, |ui| {
                let editor = egui::Id::unique("draft");
                let focused = ui.ctx().memory(|m| m.has_focus(editor));
                // consume_key also matches extra Shift/Alt modifiers.
                let enter = focused
                    && ui.ctx().input_mut(|i| {
                        let mut send = false;
                        i.events.retain(|event| {
                            if let egui::Event::Key {
                                key: Key::Enter,
                                pressed: true,
                                repeat,
                                modifiers,
                                ..
                            } = event
                                && modifiers.is_none()
                            {
                                send |= !repeat;
                                return false;
                            }
                            true
                        });
                        send
                    });
                let response = ui.add(
                    TextEdit::multiline(&mut self.draft)
                        .id(editor)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                        .char_limit(LIMIT)
                        .hint_text("Write a message…"),
                );
                if std::mem::take(&mut self.focus_editor) {
                    response.request_focus();
                }
                ui.horizontal_wrapped(|ui| {
                    if s.busy() {
                        if ui.button("Stop  ·  Esc").clicked() {
                            s.stop(now);
                        }
                    } else if !ready {
                        if ui
                            .add(primary(if s.cpu.is_some() {
                                "Browse models"
                            } else {
                                "Get model"
                            }))
                            .clicked()
                        {
                            self.navigate(1);
                        }
                    } else {
                        let can = self.confirm.is_none()
                            && !self.draft.trim().is_empty()
                            && self.draft.len() <= LIMIT
                            && s.turns.len() < 32;
                        if (ui.add_enabled(can, primary("Send")).clicked() || enter)
                            && can
                            && s.send(self.selected, &mut self.draft, now)
                        {
                            response.request_focus();
                        }
                    }
                    hint(
                        ui,
                        if s.turns.len() >= 32 {
                            "Chat full. Start a new chat."
                        } else if self.draft.len() > LIMIT {
                            "Shorten to 4,096 bytes."
                        } else {
                            "Enter sends   /   Shift+Enter adds a line"
                        },
                    );
                });
            });
        ScrollArea::vertical()
            .stick_to_bottom(true)
            .id_salt("conversation")
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if s.turns.is_empty() {
                    ui.add_space(28.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if ready {
                                "Start a local chat"
                            } else {
                                "Choose your first model"
                            })
                            .size(25.0)
                            .strong(),
                        );
                        hint(
                            ui,
                            if s.cpu.is_some() {
                                "Only locally installed models can answer. Chats stay in this session."
                            } else if ready {
                                "Replies are simulated. Your messages stay in this window."
                            } else {
                                "Try the full workflow with simulated files and replies."
                            },
                        );
                        ui.add_space(10.0);
                        if ready {
                            if ui.button("Try a sample prompt").clicked() {
                                self.draft = "What can I do offline?".into();
                                self.focus_editor = true;
                            }
                        } else if ui.add(primary("Browse models")).clicked() {
                            self.navigate(1);
                        }
                    });
                }
                for (question, answer) in &s.turns {
                    ui.add_space(12.0);
                    ui.label(RichText::new("You").strong().color(MUTED));
                    ui.add(egui::Label::new(question.as_str()).wrap().selectable(true));
                    ui.add_space(6.0);
                    ui.label(RichText::new(if s.cpu.is_some() {"Local LLM  /  CPU"} else {"Local LLM  /  Demo"}).strong().color(MINT));
                    ui.add(
                        egui::Label::new(if answer.is_empty() {
                            s.status()
                        } else {
                            answer.as_str()
                        })
                        .wrap()
                        .selectable(true),
                    );
                    ui.separator();
                }
            });
    }
    fn models(&mut self, ui: &mut Ui, s: &mut Session, now: Duration) {
        ui.heading("Models");
        if s.cpu.is_some() {
            hint(
                ui,
                "Files are verified before loading. Downloads are unavailable.",
            );
        } else {
            hint(
                ui,
                format!(
                    "Ctrl+D downloads or resumes {} in this demo.",
                    NAMES[self.selected]
                ),
            );
            hint(
                ui,
                "Simulated downloads only. No files are written or fetched.",
            );
        }
        for (i, (name, publisher, size, purpose)) in MODELS_INFO.iter().enumerate() {
            ui.add_space(5.0);
            card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(NAMES[i]).color(MINT).strong());
                    ui.strong(*name);
                    hint(ui, *size);
                });
                hint(ui, format!("{purpose}  ·  {publisher}  /  Q4_K_M"));
                ui.horizontal_wrapped(|ui| match s.files[i] {
                    Install::Empty if s.cpu.is_some() => {
                        hint(ui, "Not installed");
                    }
                    Install::Empty | Install::Paused(_) => {
                        let title = if s.failure == Some(i) {
                            "Retry"
                        } else if let Install::Paused(p) = s.files[i] {
                            ui.label(format!("Paused {p}%"));
                            "Resume"
                        } else {
                            "Download"
                        };
                        if ui
                            .add_enabled(s.transfer.is_none() && !self.prefs.locked, primary(title))
                            .clicked()
                        {
                            s.start(i, now);
                        }
                        if self.prefs.locked {
                            hint(ui, "Unlock in Settings to simulate a download.");
                        }
                        if s.failure == Some(i) {
                            ui.label("Interrupted. Retry to continue.");
                        }
                    }
                    Install::Download(_) | Install::Checking => {
                        ui.label("In progress");
                    }
                    Install::Ready => {
                        if s.loaded == Some(i) {
                            if ui.add_enabled(!s.busy(), Button::new("Unload")).clicked() {
                                s.apply(Action::Unload, now);
                            }
                        } else if ui.add_enabled(!s.busy(), primary("Load")).clicked() {
                            s.apply(Action::Load(MODELS[i]), now);
                            self.selected = i;
                        }
                        if ui.add_enabled(!s.busy(), Button::new("Chat")).clicked() {
                            self.selected = i;
                            self.navigate(0);
                        }
                        if s.cpu.is_some() {
                            hint(
                                ui,
                                if s.loaded == Some(i) {
                                    "Verified"
                                } else {
                                    "Installed"
                                },
                            );
                            return;
                        }
                        if self.confirm == Some(i) {
                            if ui.button("Confirm delete").clicked() {
                                s.apply(Action::Delete(MODELS[i]), now);
                                self.confirm = None;
                            }
                            if ui.button("Keep").clicked() {
                                self.confirm = None;
                            }
                        } else if ui.add_enabled(!s.busy(), Button::new("Delete")).clicked() {
                            self.confirm = Some(i);
                        }
                        hint(ui, "Verified");
                    }
                });
            });
        }
    }
    fn settings(&mut self, ui: &mut Ui, s: &mut Session) {
        ui.heading("Settings");
        if s.cpu.is_some() {
            hint(
                ui,
                "CPU only. Model presets set context and output limits. Decoding is greedy.",
            );
            hint(
                ui,
                "History is session-only. Downloads and search are disabled.",
            );
            hint(
                ui,
                "Idle models unload after two minutes without focus. Returning never reloads a model.",
            );
            return;
        }
        hint(
            ui,
            "Ctrl+1 Chat    Ctrl+2 Models    Ctrl+3 Settings    Esc Stop",
        );
        hint(
            ui,
            "Preview preferences last until you close the window. No inference or web requests.",
        );
        let p = &mut self.prefs;
        ui.add_space(8.0);
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.strong("Generation");
            ui.add(egui::Slider::new(&mut p.context, 512..=8192).text("Context"));
            p.output = p.output.min(p.context / 2);
            ui.add(egui::Slider::new(&mut p.output, 32..=p.context / 2).text("Output"));
            ui.add(egui::Slider::new(&mut p.temperature, 0.0..=2.0).text("Temperature"));
            ui.add(egui::Slider::new(&mut p.threads, 1..=32).text("CPU threads"));
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut p.cpu, false, "Automatic GPU fit");
                ui.selectable_value(&mut p.cpu, true, "CPU only");
            });
            ui.checkbox(&mut p.thinking, "Thinking where supported");
        });
        ui.add_space(6.0);
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.strong("Privacy");
            if ui.checkbox(&mut p.locked, "Lock offline").changed() && p.locked {
                s.cancel();
            }
            ui.checkbox(&mut p.history, "Save local history (preview only)");
            hint(ui, "No history is saved in this build.");
            ui.label("SearXNG endpoint");
            ui.add(
                TextEdit::singleline(&mut p.endpoint)
                    .char_limit(512)
                    .desired_width(f32::INFINITY)
                    .hint_text("https://example.org/search"),
            );
            hint(ui, "Web search is disabled. Use a sample address only.");
        });
        hint(
            ui,
            "Idle models unload after 2 minutes in the background. Wayland may only report focus loss, so an unfocused visible window also counts. Returning never reloads a model.",
        );
        if ui.button("Reset preferences").clicked() {
            *p = Prefs::default();
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let focus = ctx.input(|i| {
            let v = i.viewport();
            if v.minimized == Some(true) {
                Some(false)
            } else {
                v.focused
            }
        });
        if focus == self.last_focus {
            return;
        }
        self.last_focus = focus;
        if let Some(focus) = focus {
            let mut s = self.session.0.lock().unwrap();
            if s.background == focus {
                s.focus(focus, self.start.elapsed());
                self.session.1.notify_one();
            }
        }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.render(ui);
    }
}

impl App {
    fn render(&mut self, ui: &mut Ui) {
        let shared = self.session.clone();
        let mut s = shared.0.lock().unwrap();
        let now = self.start.elapsed();
        let before = s.deadline();
        for (index, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
            if ui.ctx().input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                self.navigate(index);
            }
        }
        if self.tab == 1
            && !self.prefs.locked
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::CTRL, Key::D))
        {
            s.start(self.selected, now);
        }
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            if self.confirm.is_some() {
                self.confirm = None;
            } else if s.busy() {
                s.stop(now);
            } else {
                s.cancel();
            }
        }
        ui.spacing_mut().item_spacing = egui::vec2(9.0, 8.0);
        ui.spacing_mut().button_padding = egui::vec2(11.0, 6.0);
        ui.visuals_mut().selection.stroke.color = MINT;
        egui::Panel::top("navigation")
            .frame(Frame::NONE.fill(INK).inner_margin(12))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Local LLM").size(19.0).strong().color(MINT));
                    for (i, name) in ["Chat", "Models", "Settings"].into_iter().enumerate() {
                        if ui.add(Button::new(name).selected(self.tab == i)).clicked() {
                            self.navigate(i);
                        }
                    }
                    if ui.button("Minimize").clicked() {
                        s.focus(false, now);
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Local only").color(MINT));
                    hint(
                        ui,
                        format!(
                            "{}  /  {}  /  {}",
                            if s.cpu.is_some() { "CPU" } else { "Demo" },
                            s.loaded.map_or("No weights", |i| NAMES[i]),
                            s.status()
                        ),
                    );
                    if s.busy() && self.tab != 0 && ui.button("Stop").clicked() {
                        s.stop(now);
                    }
                });
                if !s.note.is_empty() {
                    hint(ui, s.note);
                }
                if let Some((i, _)) = s.transfer {
                    let status = match s.files[i] {
                        Install::Download(p) => format!("{p}%"),
                        _ => "Verifying…".into(),
                    };
                    ui.horizontal_wrapped(|ui| {
                        hint(
                            ui,
                            format!(
                                "{}  ·  huggingface.co/{}  ·  {status}",
                                NAMES[i], MODELS_INFO[i].1
                            ),
                        );
                        if ui.button("Cancel").clicked() {
                            s.cancel();
                        }
                        if ui.button("Simulate interruption").clicked() {
                            s.cancel();
                            s.failure = Some(i);
                        }
                    });
                }
            });
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(INK).inner_margin(16))
            .show(ui, |ui| {
                if self.tab == 0 {
                    self.chat(ui, &mut s, now);
                } else {
                    ScrollArea::vertical().id_salt(self.tab).show(ui, |ui| {
                        if self.tab == 1 {
                            self.models(ui, &mut s, now);
                        } else {
                            self.settings(ui, &mut s);
                        }
                    });
                }
            });
        let title = if s.transfer.is_some() {
            "Downloading"
        } else if s.busy() {
            s.status()
        } else if s.unloaded {
            "Unloaded"
        } else if self.tab == 0 && s.loaded.is_some() {
            "Ready"
        } else {
            ["Chat", "Models", "Settings"][self.tab]
        };
        if title != self.title {
            self.title = title;
            let name = format!("Local LLM · {title}");
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Title(name));
        }
        if before != s.deadline() {
            shared.1.notify_one();
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Ok(mut s) = self.session.0.lock() {
            s.closed = true;
            self.session.1.notify_one();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::Event;
    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn keyboard_flow_at_minimum_width() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), [false; 4]);
        let frame = |app: &mut App, events| {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360., 440.),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.render(ui));
            output.textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::Num2, Modifiers::CTRL)]);
        assert_eq!(app.tab, 1);
        frame(&mut app, vec![key(Key::D, Modifiers::CTRL)]);
        {
            let mut session = app.session.0.lock().unwrap();
            assert!(session.transfer.is_some());
            while let Some(at) = session.deadline() {
                session.tick(at);
            }
        }
        frame(&mut app, vec![key(Key::Num3, Modifiers::CTRL)]);
        assert_eq!(app.tab, 2);
        frame(&mut app, vec![key(Key::Num1, Modifiers::CTRL)]);
        frame(&mut app, vec![Event::Text("Hello".to_owned())]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(app.draft, "Hello\n");
        frame(
            &mut app,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.session.0.lock().unwrap().turns.len(), 1);
        frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!app.session.0.lock().unwrap().busy());
    }
}
