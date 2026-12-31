//! Code completion popup.
use crate::{index::Index, schema::Schema, script::{self, Ctx}};
use eframe::egui::{self, text::{CCursor, CCursorRange}, Key, Modifiers};
use std::path::Path;

#[derive(Default)]
pub struct Complete { items: Vec<String>, sel: usize, start: usize, at: usize, owner: Option<egui::Id>, force: bool, accept: bool }

fn word_char(c: char) -> bool { c.is_alphanumeric() || "_:.@$".contains(c) }

fn candidates(s: &Schema, index: &Index, path: &Path, before: &str, word: &str, force: bool) -> Vec<String> {
    let (chain, last) = word.rsplit_once('.').map_or(("", word), |(a, b)| (a, b));
    let head = &before[..before.len() - word.len()];
    let line = head.rsplit('\n').next().unwrap_or("");
    // Nothing after `=` or a comparison for now.
    if line.contains('#') || line.trim_end().ends_with(['=', '<', '>']) { return vec![]; }
    let (ctx, mut scope) = script::context(s, path, head);
    if !chain.is_empty() { scope = script::chain_scope(s, chain, scope); }
    let fits = |scopes: &[String]| scope.as_ref().is_none_or(|now| scopes.is_empty() || scopes.iter().any(|x| x == now || x == "none"));
    let empty = Default::default();
    let defs = index.defs.as_deref().unwrap_or(&empty);
    let mut all: Vec<&str> = vec![];
    let part = if let Some((kind, name)) = last.split_once(':') {
        all.extend(defs.get(kind).into_iter().flatten().map(String::as_str));
        name
    } else {
        if last.is_empty() && chain.is_empty() && !force { return vec![]; }
        if !chain.is_empty() {
            all.extend(s.links.iter().filter(|(_, e)| fits(&e.scopes)).map(|(k, _)| k.as_str()));
        } else {
            let (table, scripted) = match ctx {
                Ctx::Trigger => (Some(&s.triggers), "trigger"),
                Ctx::Effect => (Some(&s.effects), "effect"),
                Ctx::None => (None, ""),
            };
            if let Some(table) = table {
                all.extend(table.iter().filter(|(_, e)| fits(&e.scopes)).map(|(k, _)| k.as_str()));
                all.extend(s.links.iter().filter(|(_, e)| fits(&e.scopes)).map(|(k, _)| k.as_str()));
                all.extend(defs.get(scripted).into_iter().flatten().map(String::as_str));
                if ctx == Ctx::Trigger { all.extend(["AND", "OR", "NOT", "NOR", "NAND"]); } else { all.extend(["if", "else_if", "else", "limit"]); }
            } else {
                // Database files and parameter blocks have no known context: offer everything.
                all.extend(s.triggers.keys().chain(s.effects.keys()).map(String::as_str));
                all.extend(["trigger", "effect"].iter().filter_map(|k| defs.get(*k)).flatten().map(String::as_str));
                all.extend(before.split(|c: char| !word_char(c)).filter(|w| w.len() > 2 && !w.contains(['.', ':'])));
                all.extend(["trigger", "immediate", "option", "effect", "possible", "visible", "is_visible", "complete", "fail", "can_enact", "on_activate", "on_timeout", "limit"]);
            }
        }
        last
    };
    let part = part.to_lowercase();
    let mut hits: Vec<(bool, &str)> = all.into_iter().filter_map(|c| { let l = c.to_lowercase(); (l != part && l.contains(&part)).then(|| (!l.starts_with(&part), c)) }).collect();
    hits.sort_unstable();
    hits.dedup();
    hits.into_iter().take(50).map(|h| h.1.to_owned()).collect()
}

impl Complete {
    /// Runs before the text box so it gets the keys first.
    pub fn before(&mut self, ui: &egui::Ui, id: egui::Id) {
        if self.owner != Some(id) { *self = Self { owner: Some(id), ..Default::default() }; }
        if !ui.memory(|m| m.has_focus(id)) { return; }
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL, Key::Space) { self.force = true; }
            if self.items.is_empty() { return; }
            let n = self.items.len();
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) { self.sel = (self.sel + 1) % n; }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) { self.sel = (self.sel + n - 1) % n; }
            if i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::NONE, Key::Enter) { self.accept = true; }
            if i.consume_key(Modifiers::NONE, Key::Escape) { self.items.clear(); ui.ctx().memory_mut(|m| m.request_focus(id)); }
        });
    }

    pub fn after(&mut self, ui: &egui::Ui, out: &egui::text_edit::TextEditOutput, text: &mut String, path: &Path, s: &Schema, index: &Index) {
        let id = out.response.id;
        let cursor = out.cursor_range.map(|r| r.primary.index);
        if !path.extension().is_some_and(|e| e == "txt") { return; }
        if let Some(at) = cursor {
            if out.response.changed() || self.force {
                let chars: Vec<char> = text.chars().take(at).collect();
                let from = chars.iter().rposition(|c| !word_char(*c)).map_or(0, |i| i + 1);
                let word: String = chars[from..].iter().collect();
                let before: String = chars.iter().collect();
                self.items = candidates(s, index, path, &before, &word, self.force);
                // Only the part after the last `.` or `:` gets replaced.
                self.start = chars.iter().rposition(|c| !word_char(*c) || *c == '.' || *c == ':').map_or(0, |i| i + 1);
                (self.sel, self.at, self.force) = (0, at, false);
            } else if at != self.at && !self.accept { self.items.clear(); }
        }
        if self.items.is_empty() { self.accept = false; return; }

        let caret = out.galley.pos_from_cursor(CCursor::new(self.at)).translate(out.galley_pos.to_vec2());
        egui::Area::new(id.with("complete")).order(egui::Order::Foreground).fixed_pos(caret.left_bottom()).constrain(true).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.set_min_width(320.0);
                let first = self.sel.saturating_sub(7);
                for (i, item) in self.items.iter().enumerate().skip(first).take(8) {
                    let r = ui.selectable_label(i == self.sel, item);
                    if r.is_pointer_button_down_on() || r.clicked() { self.sel = i; self.accept = true; }
                }
            });
        });

        if std::mem::take(&mut self.accept) {
            let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |x| x.0);
            let range = byte(self.start)..byte(self.at);
            let item = &self.items[self.sel];
            let end = self.start + item.chars().count();
            text.replace_range(range, item);
            let mut state = out.state.clone();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(end))));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
            self.items.clear();
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    /// Types into a real text box, without a window.
    #[test]
    fn pops_up_while_typing() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let (mut c, index, s) = (super::Complete::default(), Default::default(), crate::schema::load());
        let (mut text, id) = (String::new(), egui::Id::new("code"));
        let path = std::path::Path::new("m/common/history/a.txt");
        let frame = |events: Vec<egui::Event>, c: &mut super::Complete, text: &mut String| {
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
                c.before(ui, id);
                let out = egui::TextEdit::multiline(text).id(id).code_editor().show(ui);
                out.response.request_focus();
                c.after(ui, &out, text, path, &s, &index);
            }); });
        };
        frame(vec![], &mut c, &mut text);
        for ch in "add_tre".chars() { frame(vec![egui::Event::Text(ch.to_string())], &mut c, &mut text); }
        frame(vec![], &mut c, &mut text);
        assert!(c.items.contains(&"add_treasury".to_owned()), "text={text:?} items={:?}", c.items);
        frame(vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], &mut c, &mut text);
        assert!(text.starts_with("add_treasury"), "{text:?}");
    }
    #[test]
    fn suggests_by_context() {
        let (s, i) = (crate::schema::load(), Default::default());
        let path = std::path::Path::new("m/events/a.txt");
        let get = |b: &str, w: &str| super::candidates(&s, &i, path, b, w, false);
        assert!(get("e.1 = { trigger = { has_wa", "has_wa").contains(&"has_war_with".to_owned()));
        assert!(!get("e.1 = { immediate = { has_wa", "has_wa").contains(&"has_war_with".to_owned()));
        assert!(get("e.1 = { immediate = { add_tre", "add_tre").contains(&"add_treasury".to_owned()));
    }
}
