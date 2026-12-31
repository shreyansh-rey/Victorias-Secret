//! Wavy underlines for problems, with the message on hover.
use crate::script::Problem;
use eframe::egui::{self, text::CCursor, Color32, Galley, Pos2, Stroke};

pub const WARN: Color32 = Color32::from_rgb(240, 200, 100);

/// Character range to underline: the quoted word of the message if it is on the line, else the whole line.
fn span(line: &str, message: &str) -> (usize, usize) {
    let hit = message.split('`').nth(1).and_then(|w| line.find(w).map(|i| (i, i + w.len())));
    let (a, b) = hit.unwrap_or_else(|| (line.len() - line.trim_start().len(), line.trim_end().len()));
    let a = a.min(b);
    (line[..a].chars().count(), line[..b].chars().count())
}

pub fn paint(ui: &egui::Ui, problems: &[Problem], text: &str, galley: &Galley, origin: Pos2) {
    let mut lines = vec![];
    let mut at = 0;
    for l in text.split('\n') { lines.push((at, l)); at += l.chars().count() + 1; }
    let clip = ui.clip_rect();
    let pointer = ui.ctx().pointer_hover_pos().filter(|p| clip.contains(*p) && ui.ui_contains_pointer());
    let mut hovered = vec![];
    for p in problems {
        let Some(&(start, line)) = lines.get(p.line.saturating_sub(1)) else { continue };
        let (a, b) = span(line, &p.text);
        let from = galley.pos_from_cursor(CCursor::new(start + a)).translate(origin.to_vec2());
        if from.bottom() < clip.top() || from.top() > clip.bottom() { continue; }
        let to = galley.pos_from_cursor(CCursor::new(start + b)).translate(origin.to_vec2());
        let (left, right, y) = (from.left(), to.left().max(from.left() + 10.0), from.bottom() - 1.0);
        let color = if p.error { Color32::from_rgb(255, 80, 90) } else { WARN };
        let points = (0..=((right - left) / 3.0) as usize).map(|i| egui::pos2(left + i as f32 * 3.0, y + if i % 2 == 0 { 1.5 } else { -1.5 })).collect();
        ui.painter().add(egui::Shape::line(points, Stroke::new(1.5_f32, color)));
        let area = egui::Rect::from_min_max(egui::pos2(left, from.top()), egui::pos2(right, from.bottom() + 2.0));
        if pointer.is_some_and(|q| area.contains(q)) { hovered.push((color, p.text.replace('`', "'"))); }
    }
    let (Some(q), false) = (pointer, hovered.is_empty()) else { return };
    egui::Area::new(egui::Id::new("problem_tip")).order(egui::Order::Tooltip).fixed_pos(q + egui::vec2(12.0, 18.0)).constrain(true).interactable(false).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.set_min_width(360.0);
            for (color, message) in &hovered { ui.colored_label(*color, message); }
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn underlines_the_named_word() {
        assert_eq!(super::span("  is_at_war_with = x", "`is_at_war_with` is wrong."), (2, 16));
        assert_eq!(super::span("\tfoo  ", "Missing `}`."), (1, 4));
    }
}
