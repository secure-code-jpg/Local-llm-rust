use crate::{
    downloads::NAMES,
    live::{MAX_TURNS, Session},
};
use eframe::egui::{
    self, Button, Color32, Frame, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui,
};
use local_llm_core::{
    Action, Model,
    cpu::QUESTION as LIMIT,
    downloads::{MODELS, Request},
    search,
};
use std::{
    sync::{Arc, Mutex},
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
    (
        "Qwen3.5 9B",
        "unsloth",
        "5.68 GB",
        "Detailed answers and longer text",
    ),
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

#[derive(Default, PartialEq, Eq)]
enum Provider {
    #[default]
    Bundled,
    Local,
    Custom,
}

#[derive(Default)]
struct Prefs {
    locked: bool,
    endpoint: String,
    provider: Provider,
}

impl Prefs {
    fn endpoint(&self) -> Option<&str> {
        match self.provider {
            Provider::Bundled => Some(search::BUNDLED),
            Provider::Local => Some(search::LOCAL),
            Provider::Custom => {
                let raw = self.endpoint.as_str();
                (raw != search::LOCAL && search::endpoint(raw).is_some()).then_some(raw)
            }
        }
    }
}

#[derive(Default)]
struct HistoryLayout {
    width: f32,
    scale: f32,
    heights: [f32; MAX_TURNS],
}

impl HistoryLayout {
    fn show(&mut self, ui: &mut Ui, s: &Session, frame: Option<usize>) {
        let width = ui.available_width();
        let scale = ui.pixels_per_point();
        if self.width != width || self.scale != scale {
            self.width = width;
            self.scale = scale;
            self.heights.fill(0.0);
        }

        for (i, (question, answer)) in s.turns.iter().enumerate() {
            // The newest reply can grow, and empty replies show the live status.
            let latest = i + 1 == s.turns.len();
            let stable = !latest && !answer.is_empty();
            let height = self.heights[i];
            if stable && height > 0.0 {
                let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, height));
                if !ui.is_rect_visible(rect) {
                    // Like push_id, consume one widget ID and the usual item spacing.
                    ui.advance_cursor_after_rect(rect);
                    continue;
                }
            }
            let turn = ui.push_id(i, |ui| {
                let shown = frame.filter(|_| latest);
                let answer = shown.map_or(answer.as_str(), |end| &answer[..end]);
                ui.add_space(12.0);
                ui.label(RichText::new("You").strong().color(MUTED));
                ui.add(egui::Label::new(question.as_str()).wrap().selectable(true));
                ui.add_space(6.0);
                // Keep the growing answer at the bottom of the viewport.
                if let Some(hits) = s.cpu.web.sources_for(i) {
                    ui.strong("Sources");
                    for hit in hits {
                        ui.add(egui::Label::new(hit.label.as_str()).wrap());
                        ui.add(egui::Label::new(hit.url.as_str()).wrap().selectable(true));
                    }
                }
                ui.label(RichText::new("Local LLM").strong().color(MINT));
                ui.add(
                    egui::Label::new(if answer.is_empty() {
                        s.status()
                    } else {
                        answer
                    })
                    .wrap()
                    .selectable(true),
                );
                if shown.is_none()
                    && let Some(line) = &s.performance[i]
                {
                    ui.label(RichText::new(line.as_str()).size(13.0).color(MUTED));
                }
                ui.separator();
            });
            if stable {
                self.heights[i] = turn.response.rect.height();
            }
        }
    }
}

type Shared = Arc<Mutex<Session>>;
pub struct App {
    session: Shared,
    start: Instant,
    tab: usize,
    draft: String,
    history: HistoryLayout,
    prefs: Prefs,
    confirm: bool,
    focus_editor: bool,
    last_view: (Option<bool>, bool),
    title: &'static str,
}

impl App {
    pub fn connect(ctx: egui::Context) -> std::io::Result<Self> {
        let start = Instant::now();
        let session = crate::live::connect(ctx, start)?;
        Ok(Self::new(session, start))
    }

    fn new(session: Shared, start: Instant) -> Self {
        Self {
            session,
            start,
            tab: 0,
            draft: String::new(),
            history: HistoryLayout::default(),
            prefs: Prefs::default(),
            confirm: false,
            focus_editor: false,
            last_view: (None, false),
            title: "",
        }
    }
    fn navigate(&mut self, s: &mut Session, tab: usize) {
        s.downloads.dismiss();
        self.tab = tab;
        s.view(false, tab == 0);
        self.confirm = false;
        self.focus_editor = tab == 0;
    }
    fn online(&self, s: &Session) -> bool {
        MODELS[s.selected] == Model::Search && !self.prefs.locked && s.downloads.status.permitted
    }

    fn chat(&mut self, ui: &mut Ui, s: &mut Session, now: Duration) {
        if s.cpu.web.preparing() {
            ui.heading(s.status());
            if ui.button("Stop  ·  Esc").clicked() {
                s.stop(now);
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (i, label) in NAMES.iter().enumerate() {
                if s.npu && i != s.selected {
                    continue;
                }
                if ui
                    .add_enabled(!s.busy(), Button::new(*label).selected(s.selected == i))
                    .clicked()
                {
                    s.selected = i;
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
                    self.confirm = true;
                }
            }
            if ui
                .add_enabled(!s.busy() && !s.turns.is_empty(), Button::new("Delete chat"))
                .clicked()
            {
                self.confirm = true;
            }
        });
        if self.confirm {
            ui.horizontal_wrapped(|ui| {
                ui.label("Discard this chat and draft?");
                if ui.button("Discard").clicked() {
                    s.clear();
                    self.history = HistoryLayout::default();
                    self.draft.clear();
                    self.confirm = false;
                    self.focus_editor = true;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = false;
                }
            });
        }
        let ready = s.downloads.installed(s.selected);
        let online = self.online(s);
        egui::Panel::bottom("compose")
            .resizable(false)
            .frame(card())
            .show(ui, |ui| {
                if online {
                    match self.prefs.provider {
                        Provider::Bundled => hint(ui, "Lucy sends search terms to Bing and Mwmbl or checks BBC and Guardian headlines. She reads up to 3 public pages. Keep private details out."),
                        _ => {
                            hint(ui, "Lucy sends search terms to your SearXNG server and reads up to 3 public pages. Keep private details out.");
                            hint(ui, self.prefs.endpoint().unwrap_or("Choose a valid server in Settings."));
                        }
                    }
                } else if MODELS[s.selected] == Model::Search {
                    hint(ui, if self.prefs.locked {
                        "Lucy is offline. Turn off Lock offline in Settings to search."
                    } else {
                        "Lucy is offline. Flatpak network access is disabled."
                    });
                }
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
                        if !s.cpu.blocked && ui.button("Stop  ·  Esc").clicked() {
                            s.stop(now);
                        }
                    } else if !ready {
                        if ui.add(primary("Browse models")).clicked() {
                            self.navigate(s, 1);
                        }
                    } else {
                        let can = !self.confirm && s.can_send(&self.draft)
                            && (!online || self.prefs.endpoint().is_some());
                        let label = if online { "Send online" } else { "Send" };
                        if (ui.add_enabled(can, primary(label)).clicked() || enter) && can {
                            if online {
                                if let Some(endpoint) = self.prefs.endpoint() {
                                    s.ask_lucy(&mut self.draft, endpoint, now);
                                }
                            } else {
                                s.send(&mut self.draft, now);
                            }
                            response.request_focus();
                        }
                    }
                    hint(
                        ui,
                        if s.turns.len() >= MAX_TURNS {
                            "Chat full. Start a new chat."
                        } else if self.draft.len() > LIMIT {
                            "Shorten to 4,096 bytes."
                        } else if !ready {
                            "Ctrl+2 opens Models"
                        } else if online {
                            "Enter sends online   /   Shift+Enter adds a line"
                        } else {
                            "Enter sends locally   /   Shift+Enter adds a line"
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
                        if online && ready {
                            ui.heading("Ask Lucy");
                            hint(ui, "Try “What are today’s top headlines?”");
                        } else if ready {
                            ui.heading("Start a local chat");
                            hint(ui, "Chats stay in this session.");
                        } else {
                            ui.heading("Choose a model");
                            hint(ui, "Select an installed model or download one in Models.");
                        }
                    });
                }
                let frame = s.frame(now);
                if let Some((_, delay)) = frame {
                    ui.ctx().request_repaint_after(delay);
                }
                self.history.show(ui, s, frame.map(|(end, _)| end));
            });
    }
    fn models(&mut self, ui: &mut Ui, s: &mut Session, now: Duration) {
        ui.heading("Models");
        if s.npu {
            ui.strong(NAMES[s.selected]);
            hint(
                ui,
                "Only this model is mounted. Use the regular Local LLM window to download or manage models.",
            );
            return;
        }
        let manage = !s.busy() && s.loaded.is_none();
        if !manage {
            hint(
                ui,
                "Finish the current operation and unload the model to manage files.",
            );
        } else {
            hint(
                ui,
                "Download saves weights from huggingface.co. Files are verified before loading.",
            );
        }
        s.downloads.notice(ui, self.prefs.locked);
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
                if manage {
                    s.downloads.controls(ui, i, self.prefs.locked);
                }
                if s.downloads.installed(i) {
                    ui.horizontal_wrapped(|ui| {
                        if s.loaded == Some(i) {
                            if ui.add_enabled(!s.busy(), Button::new("Unload")).clicked() {
                                s.apply(Action::Unload, now);
                            }
                        } else if ui
                            .add_enabled(!s.busy() && !s.downloads.busy(), primary("Load"))
                            .clicked()
                        {
                            s.apply(Action::Load(MODELS[i]), now);
                            s.selected = i;
                        }
                        if ui.add_enabled(!s.busy(), Button::new("Chat")).clicked() {
                            s.selected = i;
                            self.navigate(s, 0);
                        }
                        hint(
                            ui,
                            if s.loaded == Some(i) {
                                "Verified"
                            } else {
                                "Installed"
                            },
                        );
                    });
                }
            });
        }
    }
    fn web_settings(&mut self, ui: &mut Ui, s: &Session) {
        ui.strong("Web search");
        ui.add_enabled_ui(!s.cpu.web.preparing(), |ui| {
            ui.radio_value(
                &mut self.prefs.provider,
                Provider::Bundled,
                "Built-in SearXNG · Bing and Mwmbl",
            );
            ui.radio_value(&mut self.prefs.provider, Provider::Local, search::LOCAL);
            ui.radio_value(&mut self.prefs.provider, Provider::Custom, "Custom HTTPS");
            if self.prefs.provider == Provider::Custom {
                ui.add(
                    TextEdit::singleline(&mut self.prefs.endpoint)
                        .char_limit(512)
                        .desired_width(f32::INFINITY)
                        .hint_text("https://example.org/search"),
                );
            }
        });
        hint(
            ui,
            match self.prefs.provider {
                Provider::Bundled => {
                    "SearXNG ranks results locally. For general headlines Lucy checks the BBC and Guardian world feeds without sending your question."
                }
                Provider::Local => {
                    "Requires your own SearXNG server on port 8888 with JSON enabled."
                }
                Provider::Custom if self.prefs.endpoint().is_none() => {
                    "Enter an HTTPS SearXNG address ending in /search."
                }
                Provider::Custom => {
                    "Use a trusted SearXNG server with JSON enabled. This setting lasts until you quit."
                }
            },
        );
        hint(
            ui,
            "Choose Search in Chat and ask a question. Lucy selects terms from that message and reads up to three public HTTPS results. Providers and sites can see your IP. Lock offline disables this.",
        );
    }

    fn settings(&mut self, ui: &mut Ui, s: &mut Session, now: Duration) {
        ui.heading("Settings");
        if s.npu {
            ui.strong("Intel AI Boost · OpenVINO");
            hint(
                ui,
                "NPU only. This session has no internet, web search or file access. The model unloads after two idle minutes in the background.",
            );
            hint(
                ui,
                "The optional folder agent runs separately. Chat cannot change its permissions.",
            );
            return;
        }
        ui.label("Intel AI Boost");
        hint(
            ui,
            "For offline NPU chat, install the optional helper and launch Local LLM · Intel NPU. Download Fast first.",
        );
        ui.separator();
        ui.checkbox(
            &mut s.cpu.vulkan,
            "Prefer Intel integrated graphics (Vulkan)",
        );
        let pending = s.cpu.requested_vulkan != s.cpu.vulkan;
        if pending && (s.loaded.is_some() || s.busy()) {
            hint(
                ui,
                "This change applies on the next load. Reload when idle to keep your chat and switch now.",
            );
            if ui
                .add_enabled(
                    !s.busy() && s.loaded.is_some() && !s.downloads.busy(),
                    Button::new("Reload model"),
                )
                .clicked()
            {
                s.reload(now);
            }
        } else {
            hint(ui, "Uses shared memory. Falls back to CPU if unavailable.");
        }
        hint(
            ui,
            "Model presets set context and output limits. Decoding is greedy.",
        );
        hint(ui, "History is session-only.");
        hint(
            ui,
            "Idle models unload after two minutes without focus. Returning never reloads a model.",
        );
        if ui
            .checkbox(&mut self.prefs.locked, "Lock offline")
            .changed()
        {
            if self.prefs.locked && s.cpu.web.preparing() {
                s.stop(now);
            }
            s.downloads.request(Request::Lock(self.prefs.locked));
        }
        self.web_settings(ui, s);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        // Bound paste events before egui clones them. The draft is our largest text field.
        for event in &mut input.events {
            if let egui::Event::Paste(text) | egui::Event::MiddleClickPaste { text, .. } = event
                && text.len() > LIMIT
                && let Some((end, _)) = text.char_indices().nth(LIMIT)
            {
                text.truncate(end);
                text.shrink_to_fit();
            }
        }
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        // Keep highlights out of Wayland PRIMARY. Explicit copy and cut use CopyText.
        output
            .platform_output
            .commands
            .retain(|cmd| !matches!(cmd, egui::OutputCommand::TextSelectionSettled(_)));
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let (focus, hidden) = ctx.input(|i| {
            let v = i.viewport();
            let hidden = v.visible() == Some(false);
            (if hidden { Some(false) } else { v.focused }, hidden)
        });
        if (focus, hidden) == self.last_view {
            return;
        }
        self.last_view = (focus, hidden);
        let mut session = self.session.lock().unwrap();
        session.view(hidden, self.tab == 0);
        if let Some(focus) = focus {
            session.focus(focus);
        }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.render(ui);
    }
}

impl App {
    fn render(&mut self, ui: &mut Ui) {
        let shared = self.session.clone();
        let mut s = shared.lock().unwrap();
        let now = self.start.elapsed();
        if let Some(question) = s.cpu.web.restore.take() {
            self.draft = question;
        }
        for (index, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
            if ui.ctx().input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                self.navigate(&mut s, index);
            }
        }
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            if s.downloads.dismiss() || self.confirm {
                self.confirm = false;
            } else if s.downloads.busy() {
                s.downloads.cancel();
            } else if s.busy() {
                s.stop(now);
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
                            self.navigate(&mut s, i);
                        }
                    }
                    if ui.button("Minimize").clicked() {
                        s.focus(false);
                        s.view(true, false);
                        self.last_view = (Some(false), true);
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(if s.npu {
                            "NPU · offline"
                        } else if self.online(&s) || s.cpu.web.preparing() {
                            "Lucy · online"
                        } else if self.prefs.locked || !s.downloads.status.permitted {
                            "Local only"
                        } else {
                            "Local chat"
                        })
                        .color(MINT),
                    );
                    if let Some(p) = s.cpu.placement {
                        let model = s.loaded.map_or("Local", |i| NAMES[i]);
                        let backend = if s.npu {
                            "Intel AI Boost"
                        } else if p.gpu_layers > 0 {
                            "Intel Vulkan"
                        } else if s.cpu.requested_vulkan {
                            "CPU fallback"
                        } else {
                            "CPU"
                        };
                        hint(
                            ui,
                            format!(
                                "{model}  /  {backend}  /  {}/{} {} layers  /  {} tokens  /  {}",
                                p.gpu_layers,
                                p.layers,
                                if s.npu { "NPU" } else { "GPU" },
                                p.context,
                                s.status()
                            ),
                        );
                    } else {
                        hint(ui, s.status());
                    }
                    if s.busy() && !s.cpu.blocked && self.tab != 0 && ui.button("Stop").clicked() {
                        s.stop(now);
                    }
                });
                if !s.note.is_empty() {
                    ui.colored_label(Color32::from_rgb(255, 198, 123), s.note.as_ref());
                }
                s.downloads.banner(ui);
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
                            self.settings(ui, &mut s, now);
                        }
                    });
                }
            });
        let title = if s.downloads.status.active.is_some() {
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
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Ok(mut s) = self.session.lock() {
            s.closed = true;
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
        use local_llm_core::{
            Command,
            cpu::Client,
            downloads::{Local, Status},
        };
        let ctx = egui::Context::default();
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let session = Session::new(tx, Status::default());
        let mut app = App::new(Arc::new(Mutex::new(session)), Instant::now());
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
        assert!(rx.try_recv().is_err());
        frame(&mut app, vec![key(Key::Num3, Modifiers::CTRL)]);
        assert_eq!(app.tab, 2);
        frame(&mut app, vec![key(Key::Num1, Modifiers::CTRL)]);
        frame(&mut app, vec![Event::Text("Hello".to_owned())]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(app.draft, "Hello\n");
        let press_enter = |app: &mut App| {
            frame(
                app,
                vec![Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            frame(app, vec![key(Key::Enter, Modifiers::NONE)]);
        };
        press_enter(&mut app);
        assert_eq!(app.draft, "Hello\n");
        assert!(app.session.lock().unwrap().turns.is_empty());
        assert!(rx.try_recv().is_err());

        let mut status = Status::default();
        status.files[Model::Medium as usize] = Local::Partial(128);
        app.session.lock().unwrap().refresh(status);
        press_enter(&mut app);
        assert!(rx.try_recv().is_err());
        assert_eq!(app.draft, "Hello\n");

        status.files[Model::Fast as usize] = Local::Present;
        app.session.lock().unwrap().refresh(status);
        press_enter(&mut app);
        assert!(app.draft.is_empty());
        assert!(
            matches!(rx.try_recv(), Ok(Client::Cpu(req)) if matches!(req.command, Command::Load {model: Model::Fast, ..}))
        );
        frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(
            matches!(rx.try_recv(), Ok(Client::Cpu(req)) if matches!(req.command, Command::Shutdown(_)))
        );
    }
}
