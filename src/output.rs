//! Game Output: the end of logs/error.log, re-read when the file changes.
use crate::{launcher, script::Problem, squiggle, terminal::Terminal, theme::{self, Hand}};
use eframe::egui::{self, RichText};
use std::{fs, io::{Read, Seek, SeekFrom}, time::{Duration, Instant, SystemTime}};

const TAIL: u64 = 128 * 1024;

#[derive(Default)]
pub struct Output { lines: Vec<String>, checked: Option<Instant>, stamp: Option<(SystemTime, u64)>, tab: Tab, term: Terminal, open_on_map: bool, closed_on_files: bool, height: f32 }
#[derive(Default, Clone, Copy, PartialEq)]
enum Tab { #[default] Log, Errors, Terminal }

impl Output {
    fn poll(&mut self) {
        if self.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) { return; }
        self.checked = Some(Instant::now());
        let path = launcher::base().join("logs").join("error.log");
        let stamp = fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if stamp == self.stamp && !self.lines.is_empty() { return; }
        self.stamp = stamp;
        let read = || -> std::io::Result<String> {
            let mut file = fs::File::open(&path)?;
            let size = file.metadata()?.len();
            file.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
            let mut bytes = vec![];
            file.read_to_end(&mut bytes)?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            // A cut-off first line is dropped.
            Ok(if size > TAIL { text.split_once('\n').map_or(String::new(), |x| x.1.to_owned()) } else { text })
        };
        self.lines = match read() {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(e) => vec![format!("No game log yet ({}): {e}", path.display())],
        };
    }
    /// Bottom panel. Starts minimized to its tab row on the Map page.
    pub fn show(&mut self, ctx: &egui::Context, frame: egui::Frame, root: &std::path::Path, on_map: bool, problems: &[Problem]) {
        self.poll();
        ctx.request_repaint_after(Duration::from_secs(1));
        let open = if on_map { self.open_on_map } else { !self.closed_on_files };
        if open {
            // The height is ours, not egui's, so nothing inside can change it: only the grip does.
            if self.height <= 0.0 { self.height = 220.0; }
            self.height = self.height.clamp(80.0, (ctx.screen_rect().height() * 0.75).max(80.0));
            egui::TopBottomPanel::bottom("output").frame(frame).resizable(false).exact_height(self.height).show(ctx, |ui| {
                let (grip, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::drag());
                let r = r.on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
                let color = if r.hovered() || r.dragged() { theme::ACCENT } else { ui.visuals().weak_text_color() };
                ui.painter().rect_filled(egui::Rect::from_center_size(grip.center(), egui::vec2(48.0, 3.0)), 2.0, color);
                self.height -= r.drag_delta().y;
                self.contents(ui, root, on_map, true, problems);
            });
        } else {
            egui::TopBottomPanel::bottom("output_min").frame(frame).show(ctx, |ui| self.contents(ui, root, on_map, false, problems));
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, root: &std::path::Path, on_map: bool, open: bool, problems: &[Problem]) {
        let mut set_open = None;
        ui.horizontal(|ui| {
            let mut button = |ui: &mut egui::Ui, which: Tab, name: &str| {
                let r = ui.selectable_label(open && self.tab == which, name).hand();
                if r.clicked() { self.tab = which; set_open = Some(true); }
                r
            };
            button(ui, Tab::Log, "Game Output");
            let tab = button(ui, Tab::Errors, "Errors");
            // Room for the badge.
            ui.add_space(6.0);
            button(ui, Tab::Terminal, "Terminal");
            if open { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("—").hand().on_hover_text("Minimize").clicked() { set_open = Some(false); }
                if self.tab == Tab::Terminal && ui.button("Restart").hand().clicked() { self.term.restart(ui.ctx()); }
            }); }
            // Count badge on the top corner of the word.
            if !problems.is_empty() {
                let count = if problems.len() > 99 { "99+".to_owned() } else { problems.len().to_string() };
                let galley = ui.painter().layout_no_wrap(count, egui::FontId::proportional(12.0), egui::Color32::WHITE);
                let badge = egui::Rect::from_center_size(tab.rect.right_top() + egui::vec2(2.0, 4.0), egui::vec2(galley.size().x.max(10.0) + 6.0, galley.size().y));
                ui.painter().rect_filled(badge, 7.0, egui::Color32::from_rgb(200, 50, 70));
                ui.painter().galley(badge.center() - galley.size() / 2.0, galley, egui::Color32::WHITE);
            }
        });
        if let Some(v) = set_open { if on_map { self.open_on_map = v; } else { self.closed_on_files = !v; } }
        if !open { return; }
        if self.tab == Tab::Terminal { self.term.show(ui, root); return; }
        if self.tab == Tab::Errors {
            let height = ui.text_style_height(&egui::TextStyle::Body);
            egui::ScrollArea::both().id_salt("errors").auto_shrink(false).show_rows(ui, height, problems.len(), |ui, rows| {
                for p in &problems[rows] {
                    let color = if p.error { theme::ACCENT } else { squiggle::WARN };
                    ui.add(egui::Label::new(RichText::new(format!("Line {}: {}", p.line, p.text)).color(color)).extend());
                }
            });
            return;
        }
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both().auto_shrink(false).stick_to_bottom(true)
            .show_rows(ui, height, self.lines.len(), |ui, rows| {
                for line in &self.lines[rows] { ui.add(egui::Label::new(RichText::new(line).monospace()).extend()); }
            });
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    #[test]
    fn terminal_keeps_height_and_takes_typing() {
        let ctx = egui::Context::default();
        let mut o = super::Output { tab: super::Tab::Terminal, ..Default::default() };
        let root = std::env::temp_dir();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 800.0));
        let frame = |o: &mut super::Output, events: Vec<egui::Event>| {
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| o.show(ctx, egui::Frame::new(), &root, false, &[]));
            egui::containers::panel::PanelState::load(&ctx, egui::Id::new("output")).map_or(0.0, |s| s.rect.height())
        };
        for _ in 0..30 { frame(&mut o, vec![]); }
        let height = frame(&mut o, vec![egui::Event::Text("dir".into())]);
        assert!(height < 260.0, "{height}");
        assert_eq!(o.term.input, "dir");
        // Drag the grip up and down: the panel follows and stays.
        for target in [400.0, 150.0] {
            let at = |h: f32| egui::pos2(450.0, 800.0 - h + 4.0);
            let button = |h: f32, pressed| egui::Event::PointerButton { pos: at(h), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let from = frame(&mut o, vec![]);
            frame(&mut o, vec![egui::Event::PointerMoved(at(from))]);
            frame(&mut o, vec![button(from, true)]);
            frame(&mut o, vec![egui::Event::PointerMoved(at(target))]);
            frame(&mut o, vec![button(target, false)]);
            for _ in 0..10 { frame(&mut o, vec![]); }
            let now = frame(&mut o, vec![]);
            assert!((now - target).abs() < 12.0, "{now} {target}");
        }
    }
}
