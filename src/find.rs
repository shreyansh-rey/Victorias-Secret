//! Find (Ctrl+F) and replace (Ctrl+H). Matching ignores ASCII case.
use crate::theme::{self, Hand};
use eframe::egui::{self, text::CCursor, Color32, Rect};
use std::{fs, path::{Path, PathBuf}};

const HEIGHT: f32 = 38.0;

#[derive(Default, Clone, Copy)]
struct Options { case: bool, word: bool }

pub struct Hit { pub path: PathBuf, pub ordinal: usize, line: usize, preview: String }

#[derive(Default)]
pub struct Find {
    open: bool, replacing: bool, focus: bool, jump: bool, query: String, with: String, at: usize, options: Options,
    all: bool, hits: Vec<Hit>,
    /// Set by the bar for the editor to act on: run a search of all files, or open a result.
    pub wanted: bool, pub go: Option<(PathBuf, usize)>,
}

/// Byte offsets of every match. ASCII lowercasing keeps offsets valid.
fn matches(text: &str, query: &str, o: Options) -> Vec<usize> {
    if query.is_empty() { return vec![]; }
    let fold = |s: &str| if o.case { s.to_owned() } else { s.to_ascii_lowercase() };
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    fold(text).match_indices(&fold(query)).map(|m| m.0)
        .filter(|&b| !o.word || (!word(text[..b].chars().next_back()) && !word(text[b + query.len()..].chars().next())))
        .collect()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() { if !p.ends_with(".git") { walk(&p, out) } } else { out.push(p) }
    }
}

// A function, not a closure, so each box borrows its text only while it is drawn.
fn field<'a>(value: &'a mut String, hint: &'static str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(value).hint_text(hint).vertical_align(egui::Align::Center).margin(egui::Margin::symmetric(10, 0))
}

impl Find {
    /// `escape` is false while the map is in use, which takes Escape itself.
    pub fn keys(&mut self, ctx: &egui::Context, escape: bool) {
        for (key, replacing) in [(egui::Key::F, false), (egui::Key::H, true)] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                (self.open, self.replacing, self.focus, self.jump) = (true, replacing, true, true);
            }
        }
        if escape && self.open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) { self.open = false; }
    }
    pub fn jump_to(&mut self, ordinal: usize) { (self.at, self.jump) = (ordinal, true); }
    /// Searches every text file of the mod. Open tabs are searched as edited, saved or not.
    pub fn search_all(&mut self, root: &Path, open: &[(&Path, &str)]) {
        let mut files = vec![];
        walk(root, &mut files);
        files.sort();
        self.hits.clear();
        for path in files {
            let text = match open.iter().find(|t| t.0 == path) {
                Some(t) => t.1.to_owned(),
                // Binary files are not UTF-8 and are skipped.
                None => match fs::read_to_string(&path) { Ok(s) => s, Err(_) => continue },
            };
            let text = text.trim_start_matches('\u{feff}');
            for (ordinal, b) in matches(text, &self.query, self.options).into_iter().enumerate() {
                let line = text[..b].matches('\n').count();
                let preview = text.lines().nth(line).unwrap_or("").trim().chars().take(120).collect();
                self.hits.push(Hit { path: path.clone(), ordinal, line: line + 1, preview });
                if self.hits.len() >= 2000 { return; }
            }
        }
    }
    pub fn bar(&mut self, ui: &mut egui::Ui, text: &mut String, root: &Path, locked: bool) {
        if !self.open { return; }
        let found = matches(text, &self.query, self.options);
        let n = found.len();
        self.at = if n == 0 { 0 } else { self.at % n };
        // One height and fixed column widths keep the two rows lined up.
        ui.spacing_mut().interact_size.y = HEIGHT;
        let size = |w| egui::vec2(w, HEIGHT);
        ui.horizontal_wrapped(|ui| {
            let input = ui.add_sized(size(280.0), field(&mut self.query, "Find"));
            if self.focus { input.request_focus(); self.focus = false; }
            if input.changed() { self.at = 0; self.jump = true; self.hits.clear(); }
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter { input.request_focus(); }
            if ui.add_sized(size(120.0), egui::Button::new("Previous")).hand().clicked() && n > 0 { self.at = (self.at + n - 1) % n; self.jump = true; }
            let next = ui.add_sized(size(140.0), egui::Button::new("Next")).hand().clicked();
            if (next || enter) && n > 0 { self.at = (self.at + 1) % n; self.jump = true; }
            if (next || enter) && self.all { self.wanted = true; }
            if ui.add_sized(size(HEIGHT), egui::Button::new("×")).hand().clicked() { self.open = false; }
            ui.label(if n == 0 { "No matches".to_owned() } else { format!("{} of {n}", self.at + 1) });
        });
        if self.replacing && !locked {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(size(280.0), field(&mut self.with, "Replace with"));
                if ui.add_sized(size(120.0), egui::Button::new("Replace")).hand().clicked() {
                    if let Some(&b) = found.get(self.at) {
                        text.replace_range(b..b + self.query.len(), &self.with);
                        // Step over the new text so it is not matched again straight away.
                        self.at = matches(text, &self.query, self.options).iter().position(|&m| m >= b + self.with.len()).unwrap_or(0);
                        self.jump = true;
                    }
                }
                if ui.add_sized(size(140.0), egui::Button::new("Replace all")).hand().clicked() {
                    for &b in found.iter().rev() { text.replace_range(b..b + self.query.len(), &self.with); }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            let case = ui.checkbox(&mut self.options.case, "Match case").hand().changed();
            let word = ui.checkbox(&mut self.options.word, "Match whole word only").hand().changed();
            let all = ui.checkbox(&mut self.all, "Find in all documents").hand().changed();
            if case || word || all { self.at = 0; self.jump = true; self.hits.clear(); self.wanted = self.all; }
        });
        if self.all {
            ui.label(if self.hits.is_empty() { "Press Enter to search the whole mod".to_owned() } else { format!("{} results", self.hits.len()) });
            let height = ui.text_style_height(&egui::TextStyle::Button) + ui.spacing().button_padding.y * 2.0;
            egui::ScrollArea::vertical().id_salt("hits").max_height(180.0).show_rows(ui, height.max(HEIGHT), self.hits.len(), |ui, rows| {
                theme::flat(ui);
                for hit in &self.hits[rows] {
                    let file = hit.path.strip_prefix(root).unwrap_or(&hit.path).display();
                    let row = egui::Button::new(format!("{file}:{}   {}", hit.line, hit.preview)).truncate();
                    if ui.add(row).hand().clicked() { self.go = Some((hit.path.clone(), hit.ordinal)); }
                }
            });
        }
        ui.separator();
    }
    /// Paints matches over the laid out text and scrolls to the current one after a move.
    pub fn paint(&mut self, ui: &mut egui::Ui, text: &str, galley: &egui::Galley, origin: egui::Pos2) {
        if !self.open { return; }
        let (mut byte, mut chars) = (0, 0);
        let length = self.query.chars().count();
        for (i, b) in matches(text, &self.query, self.options).into_iter().enumerate() {
            chars += text[byte..b].chars().count();
            byte = b;
            let a = galley.pos_from_cursor(CCursor::new(chars));
            let z = galley.pos_from_cursor(CCursor::new(chars + length));
            let rect = Rect::from_min_max(a.min, z.max).translate(origin.to_vec2());
            let current = i == self.at;
            let fill = if current { theme::ACCENT.gamma_multiply(0.45) } else { Color32::from_white_alpha(30) };
            ui.painter().rect_filled(rect, 3.0, fill);
            if current && self.jump { ui.scroll_to_rect(rect, Some(egui::Align::Center)); self.jump = false; }
        }
    }
}
