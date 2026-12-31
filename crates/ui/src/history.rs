//! Transcript selection lives in the chat, independent of which labels are on screen.
use super::{MINT, MUTED};
use crate::live::{MAX_TURNS, Session};
use eframe::egui::{
    self, Event, Galley, Key, Label, Modifiers, Pos2, Rect, Response, RichText, Sense, Ui,
    text::{CCursor, CCursorRange},
    text_selection::{TextCursorState, visuals},
};
use std::sync::Arc;

enum Kind {
    User,
    Question,
    Sources,
    Assistant,
    Text,
}

// Rendering and explicit copy must see exactly the same text, including
// Lucy's references and only the displayed prefix of a streaming answer.
fn parts(s: &Session, i: usize, frame: Option<usize>) -> impl Iterator<Item = (Kind, &str)> {
    let (question, answer) = &s.turns[i];
    let shown = frame.filter(|_| i + 1 == s.turns.len());
    let answer = shown.map_or(answer.as_str(), |end| answer.get(..end).unwrap_or_default());
    let sources = s.cpu.web.sources_for(i);
    [(Kind::User, "You"), (Kind::Question, question.as_str())]
        .into_iter()
        .chain(sources.map(|_| (Kind::Sources, "Sources")))
        .chain(sources.into_iter().flatten().flat_map(|hit| {
            [
                (Kind::Text, hit.label.as_str()),
                (Kind::Text, hit.url.as_str()),
            ]
        }))
        .chain([(Kind::Assistant, "Local LLM")])
        .chain((!answer.is_empty()).then_some((Kind::Text, answer)))
}

// (turn, label within that turn). The chat only appends until cleared.
type Part = (usize, usize);

#[derive(Default, Clone, Copy, PartialEq)]
struct Point {
    part: Part,
    cursor: CCursor,
}

#[derive(Default)]
struct Selection {
    anchor: Point,
    head: Point,
    column: Option<f32>,
    dragging: bool,
}

impl Selection {
    fn range(&self, part: Part, end: impl FnOnce() -> CCursor) -> Option<CCursorRange> {
        let (a, b) = if self.anchor.part <= self.head.part {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        if !(a.part..=b.part).contains(&part) {
            return None;
        }
        let start = if part == a.part {
            a.cursor
        } else {
            CCursor::default()
        };
        let stop = if part == b.part { b.cursor } else { end() };
        Some(CCursorRange::two(start, stop))
    }

    fn copy(&self, s: &Session, frame: Option<usize>) -> String {
        let mut out = String::new();
        let first = self.anchor.part.min(self.head.part);
        let last = self.anchor.part.max(self.head.part);
        for i in first.0..=last.0 {
            for (j, (kind, text)) in parts(s, i, frame).enumerate() {
                let part = (i, j);
                if !(first..=last).contains(&part) {
                    continue;
                }
                if part != first {
                    out.push_str(if matches!(kind, Kind::User) {
                        "\n\n"
                    } else {
                        "\n"
                    });
                }
                if part != first && part != last {
                    out.push_str(text);
                } else if let Some(range) = self.range(part, || CCursor::end_of_str(text)) {
                    out.push_str(range.slice_str(text));
                }
            }
        }
        out
    }
}

// Only retain layout objects between layout and paint in the same frame.
struct Block {
    part: Part,
    pos: Pos2,
    galley: Arc<Galley>,
}

impl Block {
    fn point(&self, cursor: CCursor) -> Point {
        Point {
            part: self.part,
            cursor,
        }
    }

    fn paint(mut self, ui: &Ui, selection: Option<&Selection>) {
        if !ui.is_rect_visible(Rect::from_min_size(self.pos, self.galley.size())) {
            return;
        }
        if let Some(selection) = selection
            && let Some(range) = selection.range(self.part, || self.galley.end())
        {
            if selection.head == selection.anchor {
                visuals::paint_cursor_end(ui.painter(), ui.visuals(), self.caret(range.primary));
            } else {
                // egui clones the selected rows when highlighting. Limit that work
                // to the visible rows even for a selection spanning a long reply.
                let [mut start, mut end] = range.sorted_cursors();
                let top = ui.clip_rect().top() - self.pos.y;
                let bottom = ui.clip_rect().bottom() - self.pos.y;
                if top > 0.0 {
                    let first = self.galley.cursor_from_pos(egui::vec2(0.0, top));
                    if start.index < first.index {
                        start = first;
                    }
                }
                if bottom < self.galley.size().y {
                    let last = self
                        .galley
                        .cursor_from_pos(egui::vec2(self.galley.size().x, bottom));
                    if end.index > last.index {
                        end = last;
                    }
                }
                if start.index < end.index {
                    let highlight = CCursorRange::two(start, end);
                    visuals::paint_text_selection(&mut self.galley, ui.visuals(), &highlight, None);
                }
            }
        }
        ui.painter()
            .galley(self.pos, self.galley, ui.visuals().text_color());
    }

    fn at_x(&self, x: f32, bottom: bool) -> Point {
        let y = if bottom { self.galley.size().y } else { 0.0 };
        self.point(self.galley.cursor_from_pos(egui::vec2(x, y)))
    }

    fn caret(&self, cursor: CCursor) -> Rect {
        self.galley
            .pos_from_cursor(cursor)
            .translate(self.pos.to_vec2())
    }
}

fn nearest(blocks: &[Block], pos: Pos2) -> Option<Point> {
    let line = blocks.iter().min_by(|a, b| {
        let distance = |line: &Block| {
            let y = pos.y - line.pos.y;
            (-y).max(y - line.galley.size().y).max(0.0)
        };
        distance(a).total_cmp(&distance(b))
    })?;
    Some(line.point(line.galley.cursor_from_pos(pos - line.pos)))
}

#[derive(Default)]
pub(super) struct HistoryLayout {
    width: f32,
    scale: f32,
    heights: [f32; MAX_TURNS],
    blocks: Vec<Block>,
    selection: Selection,
}

impl HistoryLayout {
    pub fn dragging(&self) -> bool {
        self.selection.dragging
    }

    pub fn show(&mut self, ui: &mut Ui, s: &Session, frame: Option<usize>) {
        if s.turns.is_empty() {
            return;
        }
        let width = ui.available_width();
        let scale = ui.pixels_per_point();
        if self.width != width || self.scale != scale {
            self.width = width;
            self.scale = scale;
            self.heights.fill(0.0);
        }
        let view = ui.clip_rect();
        let focus = ui.interact(
            view,
            ui.scope_id().with("transcript"),
            Sense::focusable_noninteractive(),
        );
        let nav = ui.input(|input| input.events.iter().find_map(navigation));
        if matches!(nav, Some((Key::A, _))) && ui.memory(|m| m.focused().is_none()) {
            focus.request_focus();
        }
        let movement = nav
            .map(|(key, _)| key)
            .filter(|key| *key != Key::A && focus.has_focus());
        self.layout(ui, s, frame, &focus, movement);
        // A wheel scroll can move the pressed label off screen without ever
        // moving the pointer. egui otherwise treats its release as an outside click.
        if self.dragging() && ui.input(|i| i.focused && i.pointer.primary_released()) {
            focus.request_focus();
        }
        let focused = focus.has_focus();
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    focus.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            self.selection.drag(ui, &self.blocks);
            if nav.is_some() {
                self.selection.keyboard(ui, &self.blocks);
            }
            let copy = ui.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::Copy | Event::Cut))
            });
            if copy && self.selection.head != self.selection.anchor {
                ui.copy_text(self.selection.copy(s, frame));
            }
        } else {
            self.selection.dragging = false;
        }

        for block in self.blocks.drain(..) {
            block.paint(ui, focused.then_some(&self.selection));
        }
    }

    fn layout(
        &mut self,
        ui: &mut Ui,
        s: &Session,
        frame: Option<usize>,
        focus: &Response,
        movement: Option<Key>,
    ) {
        let mut view = ui.clip_rect();
        if matches!(movement, Some(Key::PageUp | Key::PageDown)) {
            view = view.expand(view.height());
        }
        let target = self.selection.head.part.0;
        for (i, (_, answer)) in s.turns.iter().enumerate() {
            let latest = i + 1 == s.turns.len();
            let stable = !latest && !answer.is_empty();
            let height = self.heights[i];
            if stable && height > 0.0 {
                let rect = Rect::from_min_size(ui.cursor().min, egui::vec2(self.width, height));
                // Allow a cursor to cross into an adjacent turn on a key press.
                let needed = movement.is_some()
                    && (i.abs_diff(target) <= 1 || (i == 0 && movement == Some(Key::Home)));
                if !needed && !rect.intersects(view) {
                    ui.advance_cursor_after_rect(rect);
                    continue;
                }
            }
            let turn = ui.push_id(i, |ui| {
                ui.add_space(12.0);
                for (j, (kind, text)) in parts(s, i, frame).enumerate() {
                    let label = match kind {
                        Kind::User => Label::new(RichText::new(text).strong().color(MUTED)),
                        Kind::Assistant => Label::new(RichText::new(text).strong().color(MINT)),
                        Kind::Sources => Label::new(RichText::new(text).strong()),
                        _ => Label::new(text).wrap(),
                    };
                    let (pos, galley, response) = label.selectable(true).layout_in_ui(ui);
                    let line = Block {
                        part: (i, j),
                        pos,
                        galley,
                    };
                    if response.contains_pointer() {
                        self.selection.press(ui, focus, &response, &line);
                    }
                    response.on_hover_cursor(egui::CursorIcon::Text);
                    self.blocks.push(line);
                    if matches!(kind, Kind::Question) {
                        ui.add_space(6.0);
                    }
                }
                if answer.is_empty() {
                    ui.label(s.status());
                }
                if (!latest || frame.is_none())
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

impl Selection {
    fn press(&mut self, ui: &Ui, focus: &Response, response: &Response, line: &Block) {
        if !ui.input(|i| i.pointer.primary_pressed()) {
            return;
        }
        let Some(pointer) = ui.ctx().pointer_interact_pos() else {
            return;
        };
        let cursor = line.galley.cursor_from_pos(pointer - line.pos);
        // Reuse egui's Unicode word and line selection on double/triple click.
        let mut state = TextCursorState::default();
        state.pointer_interaction(ui, response, cursor, &line.galley, false);
        if let Some(range) = state.char_range() {
            if !focus.has_focus() || !ui.input(|i| i.modifiers.shift) {
                self.anchor = line.point(range.secondary);
            }
            self.head = line.point(range.primary);
            self.column = None;
            self.dragging = true;
            focus.request_focus();
        }
    }

    fn drag(&mut self, ui: &Ui, blocks: &[Block]) {
        if !self.dragging {
            return;
        }
        let (down, moved, pointer, dt) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.is_decidedly_dragging() || i.smooth_scroll_delta().y != 0.0,
                i.pointer.interact_pos(),
                i.stable_dt.min(0.05),
            )
        });
        self.dragging = down;
        let Some(pointer) = pointer.filter(|_| moved) else {
            return;
        };
        ui.set_cursor_icon(egui::CursorIcon::Text);
        let view = ui.clip_rect();
        if !view.is_positive() {
            return;
        }
        let pos = view.clamp(pointer);
        if let Some(point) = nearest(blocks, pos) {
            self.head = point;
        }

        // Scroll faster as the pointer moves past the edge. Stop requesting
        // frames as soon as the pointer is released or the limit is reached.
        let edge = 24.0_f32.min(view.height() / 3.0);
        let top = (view.top() + edge - pointer.y).max(0.0);
        let bottom = (pointer.y - view.bottom() + edge).max(0.0);
        let content = ui.min_rect();
        let delta = ((top - bottom).clamp(-64.0, 64.0) * 16.0 * dt).clamp(
            (view.bottom() - content.bottom()).min(0.0),
            (view.top() - content.top()).max(0.0),
        );
        if down && delta.abs() > 0.5 {
            ui.scroll_with_delta(egui::vec2(0.0, delta));
        }
    }

    fn keyboard(&mut self, ui: &Ui, blocks: &[Block]) {
        let Some(last) = blocks.last() else { return };
        let os = ui.ctx().os();
        let page = ui.clip_rect().height();
        let mut scroll = false;
        ui.input(|input| {
            for (key, modifiers) in input.events.iter().filter_map(navigation) {
                let ctrl = modifiers.ctrl || modifiers.command;
                if key == Key::A {
                    self.anchor = Point::default();
                    self.head = last.point(last.galley.end());
                    self.column = None;
                    continue;
                }
                if ctrl && matches!(key, Key::Home | Key::End) {
                    self.head = if key == Key::Home {
                        Point::default()
                    } else {
                        last.point(last.galley.end())
                    };
                    self.column = None;
                } else if let Some(index) = blocks.iter().position(|l| l.part == self.head.part) {
                    let line = &blocks[index];
                    let cursor = self.head.cursor;
                    if matches!(key, Key::PageUp | Key::PageDown) {
                        let rect = line.caret(cursor);
                        let distance = (page - rect.height()).max(rect.height());
                        let mut pos = rect.center();
                        pos.y += if key == Key::PageDown {
                            distance
                        } else {
                            -distance
                        };
                        self.head = nearest(blocks, pos).unwrap_or(self.head);
                        self.column = None;
                    } else {
                        let mut range = CCursorRange::one(cursor);
                        range.h_pos = self.column;
                        range.on_key_press(os, &line.galley, &modifiers, key);
                        let prev = blocks[..index].last();
                        let next = blocks.get(index + 1);
                        // At a label boundary, continue on the neighboring line.
                        let adjacent = match key {
                            Key::ArrowUp | Key::ArrowDown if !ctrl && range.h_pos.is_none() => {
                                let up = key == Key::ArrowUp;
                                let x = self
                                    .column
                                    .unwrap_or_else(|| line.galley.pos_from_cursor(cursor).left());
                                range.h_pos = Some(x);
                                (if up { prev } else { next }).map(|p| p.at_x(x, up))
                            }
                            Key::ArrowLeft if range.primary == cursor => {
                                prev.map(|p| p.point(p.galley.end()))
                            }
                            Key::ArrowRight if range.primary == cursor => {
                                next.map(|p| p.point(p.galley.begin()))
                            }
                            _ => None,
                        };
                        self.head = adjacent.unwrap_or_else(|| line.point(range.primary));
                        self.column = range.h_pos;
                    }
                }
                if !modifiers.shift && !self.dragging {
                    self.anchor = self.head;
                }
                scroll = true;
            }
        });
        if scroll && let Some(line) = blocks.iter().find(|l| l.part == self.head.part) {
            ui.scroll_to_rect(line.caret(self.head.cursor), None);
        }
    }
}

fn navigation(event: &Event) -> Option<(Key, Modifiers)> {
    let Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = *event
    else {
        return None;
    };
    match key {
        Key::A if modifiers.ctrl || modifiers.command => Some((key, modifiers)),
        Key::ArrowUp
        | Key::ArrowDown
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::PageUp
        | Key::PageDown
        | Key::Home
        | Key::End => Some((key, modifiers)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{OutputCommand, PointerButton, pos2, vec2};

    #[test]
    fn selection_follows_scroll_and_copies_offscreen_text() {
        let ctx = egui::Context::default();
        let (tx, _rx) = std::sync::mpsc::sync_channel(1);
        let mut session = Session::new(tx, Default::default());
        for i in 0..5 {
            session.turns.push((
                format!("question {i}"),
                format!("reply {i} 🌍\nsecond line"),
            ));
        }
        let mut history = HistoryLayout::default();
        let mut tick = 0;
        let mut frame = |events: Vec<Event>| {
            tick += 1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(340.0, 160.0))),
                time: Some(f64::from(tick) / 40.0),
                events,
                ..Default::default()
            };
            let mut offset = 0.0;
            let mut output = ctx.run_ui(input, |ui| {
                let scroll = egui::ScrollArea::vertical()
                    .animated(false)
                    .stick_to_bottom(!history.dragging())
                    .show(ui, |ui| history.show(ui, &session, None));
                offset = scroll.state.clamped_offset().y;
            });
            output.textures_delta.clear();
            let text = output
                .platform_output
                .commands
                .into_iter()
                .find_map(|cmd| match cmd {
                    OutputCommand::CopyText(text) => Some(text),
                    _ => None,
                });
            (offset, text)
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let key = |key, modifiers| Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        };
        frame(vec![]);
        frame(vec![]);
        let end_point = pos2(40.0, 135.0);
        let above = pos2(4.0, -40.0);
        frame(vec![
            Event::PointerMoved(end_point),
            button(end_point, true),
        ]);
        frame(vec![Event::PointerMoved(above)]);
        for _ in 0..24 {
            frame(vec![]);
        }
        let (top, no_copy) = frame(vec![button(above, false)]);
        assert!(no_copy.is_none());
        let (_, up) = frame(vec![Event::Copy]);
        assert!(top < 1.0, "{top}");
        let up = up.unwrap();
        assert!(
            up.starts_with("You\nquestion 0") && up.contains("reply 4"),
            "{up:?}"
        );
        let start = pos2(4.0, 37.0);
        let bottom = pos2(100.0, 190.0);
        frame(vec![Event::PointerMoved(start), button(start, true)]);
        frame(vec![Event::PointerMoved(bottom)]);
        for _ in 0..24 {
            frame(vec![]);
        }
        let (end, selected) = frame(vec![button(bottom, false), Event::Copy]);
        assert!(end > 300.0, "{end}");
        let selected = selected.unwrap();
        assert!(
            selected.contains("reply 0 🌍") && selected.contains("reply 4 🌍"),
            "{selected:?}"
        );
        let (up, _) = frame(vec![key(Key::PageUp, Modifiers::SHIFT)]);
        assert!(up < end);
        let (top, _) = frame(vec![key(Key::Home, Modifiers::CTRL | Modifiers::SHIFT)]);
        assert!(top <= 12.0);
        frame(vec![]);
        frame(vec![Event::PointerMoved(start), button(start, true)]);
        frame(vec![button(start, false)]);
        let (_, part) = frame(vec![key(Key::ArrowRight, Modifiers::SHIFT), Event::Copy]);
        assert_eq!(part.as_deref(), Some("u"));
        let (_, unexported) = frame(vec![key(Key::A, Modifiers::CTRL)]);
        assert!(unexported.is_none());
        let (_, all) = frame(vec![Event::Copy]);
        let all = all.unwrap();
        assert!(all.starts_with("You\nquestion 0") && all.ends_with("reply 4 🌍\nsecond line"));
    }
}
