use eframe::egui::{self, Color32, RichText, Stroke, vec2};

const MINT: Color32 = Color32::from_rgb(104, 227, 188);
const INK: Color32 = Color32::from_rgb(18, 27, 33);
const MUTED: Color32 = Color32::from_rgb(171, 188, 196);

pub struct Welcome;

impl eframe::App for Welcome {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(INK).inner_margin(24))
            .show(ui, |ui| {
                let space = (ui.available_height() - 196.0).max(0.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(space * 0.45);
                    let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, 18, MINT);
                    let origin = rect.min;
                    let stroke = Stroke::new(5.0, INK);
                    for (y, end) in [(22.0, 46.0), (33.0, 46.0), (44.0, 33.0)] {
                        p.line_segment([origin + vec2(18.0, y), origin + vec2(end, y)], stroke);
                    }
                    ui.add_space(16.0);
                    ui.label(RichText::new("Local LLM").size(32.0).color(Color32::WHITE));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Wayland preview").size(16.0).color(MINT));
                    ui.add_space(10.0);
                    ui.label(RichText::new("Chat and models are not available yet.").color(MUTED));
                    ui.add_space(space * 0.55);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Flatpak  /  OpenGL").small().color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    });
                });
            });
    }
}
