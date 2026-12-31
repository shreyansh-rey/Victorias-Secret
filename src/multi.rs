//! Multiple cursors. Ctrl+Alt+Up/Down adds one; typing and deleting then act at every cursor.
//! egui's text box has a single cursor, so while several exist the edits are applied here.
use crate::theme;
use eframe::egui::{self, text::{CCursor, CCursorRange}, Event, Key};

#[derive(Default)]
pub struct Multi { owner: Option<egui::Id>, carets: Vec<usize>, primary: usize, column: usize }

enum Op { Insert(String), Enter, Back, Delete, Left, Right, Home, End }

fn line_start(t: &[char], at: usize) -> usize { t[..at].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1) }
fn line_end(t: &[char], at: usize) -> usize { t[at..].iter().position(|&c| c == '\n').map_or(t.len(), |i| at + i) }

impl Multi {
    pub fn clear(&mut self) { self.carets.clear(); }

    fn add(&mut self, t: &[char], down: bool) {
        let edge = if down { self.carets.iter().max() } else { self.carets.iter().min() };
        let Some(&from) = edge else { return };
        let start = if down {
            let end = line_end(t, from);
            if end == t.len() { return; }
            end + 1
        } else {
            let start = line_start(t, from);
            if start == 0 { return; }
            line_start(t, start - 1)
        };
        self.carets.push(start + self.column.min(line_end(t, start) - start));
    }

    fn apply(&mut self, t: &mut Vec<char>, op: &Op) {
        self.carets.sort_unstable();
        self.carets.dedup();
        let at = self.carets.iter().position(|&c| c == self.primary).unwrap_or(0);
        let mut shift = 0isize;
        for c in &mut self.carets {
            let p = c.saturating_add_signed(shift).min(t.len());
            let before = t.len() as isize;
            *c = match op {
                Op::Insert(s) => { t.splice(p..p, s.chars()); p + s.chars().count() }
                Op::Enter => {
                    let line = &t[line_start(t, p)..p];
                    let blank = line.iter().all(|c| c.is_whitespace());
                    let indent = line.iter().take_while(|c| !blank && (**c == ' ' || **c == '\t'));
                    let new: Vec<char> = std::iter::once('\n').chain(indent.copied()).collect();
                    let n = new.len();
                    t.splice(p..p, new);
                    p + n
                }
                Op::Back if p > 0 => { t.remove(p - 1); p - 1 }
                Op::Delete if p < t.len() => { t.remove(p); p }
                Op::Left => p.saturating_sub(1),
                Op::Right => (p + 1).min(t.len()),
                Op::Home => line_start(t, p),
                Op::End => line_end(t, p),
                _ => p,
            };
            shift += t.len() as isize - before;
        }
        self.primary = self.carets[at];
    }

    /// Runs before the text box, taking the keys it handles. Returns true if the cursors changed.
    pub fn before(&mut self, ui: &egui::Ui, id: egui::Id, text: &mut String) -> bool {
        if self.owner != Some(id) { self.clear(); self.owner = Some(id); }
        if !ui.memory(|m| m.has_focus(id)) { self.clear(); return false; }
        let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) else { return false };
        let Some(range) = state.cursor.char_range() else { return false };
        let mut chars: Vec<char> = text.chars().collect();
        let mut used = false;
        ui.input_mut(|input| input.events.retain(|event| {
            let many = self.carets.len() > 1;
            let op = match event {
                Event::Key { key: key @ (Key::ArrowUp | Key::ArrowDown), pressed: true, modifiers, .. } if modifiers.command && modifiers.alt => {
                    if self.carets.is_empty() {
                        self.primary = range.primary.index.min(chars.len());
                        self.column = self.primary - line_start(&chars, self.primary);
                        self.carets.push(self.primary);
                    }
                    self.add(&chars, *key == Key::ArrowDown);
                    used = true;
                    return false;
                }
                Event::Text(s) | Event::Paste(s) if many => Op::Insert(s.replace("\r\n", "\n")),
                Event::Key { key, pressed: true, modifiers, .. } if many => match key {
                    Key::Enter => Op::Enter,
                    Key::Tab => Op::Insert("\t".into()),
                    Key::Backspace => Op::Back,
                    Key::Delete => Op::Delete,
                    Key::ArrowLeft => Op::Left,
                    Key::ArrowRight => Op::Right,
                    Key::Home => Op::Home,
                    Key::End => Op::End,
                    Key::Escape => { self.carets.clear(); return false; }
                    // Undo, vertical moves and other commands go back to one cursor.
                    Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown => { self.carets.clear(); return true; }
                    _ => { if modifiers.command { self.carets.clear(); } return true; }
                },
                Event::PointerButton { pressed: true, .. } => { self.carets.clear(); return true; }
                _ => return true,
            };
            self.apply(&mut chars, &op);
            used = true;
            false
        }));
        if used {
            *text = chars.into_iter().collect();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(self.primary))));
            state.store(ui.ctx(), id);
        }
        used
    }

    pub fn paint(&self, ui: &egui::Ui, galley: &egui::Galley, origin: egui::Pos2) {
        if self.carets.len() < 2 { return; }
        for &c in &self.carets {
            let r = galley.pos_from_cursor(CCursor::new(c)).translate(origin.to_vec2());
            ui.painter().line_segment([r.left_top(), r.left_bottom()], egui::Stroke::new(2.0_f32, theme::ACCENT));
        }
    }
}
