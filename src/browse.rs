//! Left panel views: the icon rail, the Game outline and the Assets tree.
//! Lists are read in the background and drawn row by row, so large game folders stay smooth.
use crate::{jump::{self, Kind}, mapview, pops, theme::{self, Hand}};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, StrokeKind};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::mpsc};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum View { #[default] Directory, Game, Assets }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section { Cultures, Religions, Countries, Characters, Laws, Journal, Events }
impl Section {
    const ALL: [Section; 7] = [Section::Cultures, Section::Religions, Section::Countries, Section::Characters, Section::Laws, Section::Journal, Section::Events];
    fn title(self) -> &'static str {
        match self { Section::Cultures => "Cultures", Section::Religions => "Religions", Section::Countries => "Countries", Section::Characters => "Characters",
            Section::Laws => "Laws", Section::Journal => "Journal Entries", Section::Events => "Events" }
    }
    fn folders(self) -> &'static [&'static str] {
        match self { Section::Cultures => &["common/cultures"], Section::Religions => &["common/religions"], Section::Countries => &["common/country_definitions"],
            Section::Characters => &["common/character_templates", "common/history/characters"], Section::Laws => &["common/laws"],
            Section::Journal => &["common/journal_entries"], Section::Events => &["events"] }
    }
}

/// One definition found in a script file.
pub struct Found { pub id: String, names: Vec<String>, pub at: usize, pub len: usize }

/// Definitions of a text in order. `at` and `len` are bytes of the name that starts each one.
pub fn parse(section: Section, text: &str) -> Vec<Found> {
    let t = pops::tokens(text);
    let word = |i: usize| t.get(i).map_or("", |r| &text[r.clone()]);
    let mut out: Vec<Found> = vec![];
    // Names of the open blocks, and the definition being read with its depth.
    let mut stack: Vec<&str> = vec![];
    let mut open: Option<(usize, Found)> = None;
    for i in 0..t.len() {
        match word(i) {
            "{" => {
                let named = i >= 2 && word(i - 1) == "=";
                // `name ?= {` puts a `?` between the name and the `=`.
                let name = if !named { "" } else if word(i - 2) == "?" && i >= 3 { word(i - 3) } else { word(i - 2) };
                let character = section == Section::Characters && name == "create_character";
                // History characters sit deep inside; everything else is a top level entry.
                let top = named && stack.is_empty() && !matches!(name, "CHARACTERS") && !name.starts_with("c:");
                if open.is_none() && (character || top) {
                    let key = name.rsplit(':').next().unwrap_or(name);
                    let owner = stack.iter().rev().find_map(|s| s.strip_prefix("c:"));
                    let id = if character { owner.unwrap_or("").to_owned() } else { key.to_owned() };
                    open = Some((stack.len() + 1, Found { id, names: vec![], at: t[i - 2].start, len: name.len() }));
                }
                stack.push(name);
            }
            "}" => {
                if open.as_ref().is_some_and(|o| o.0 == stack.len()) { if let Some((_, f)) = open.take() { out.push(f); } }
                stack.pop();
            }
            "=" if open.as_ref().is_some_and(|o| o.0 == stack.len()) => {
                let (field, value) = (word(i.wrapping_sub(1)), word(i + 1).trim_matches('"'));
                let wanted = match section {
                    Section::Events => field == "title",
                    Section::Characters => matches!(field, "first_name" | "last_name" | "template"),
                    _ => false,
                };
                if wanted && value != "{" { if let Some((_, f)) = &mut open { f.names.push(value.to_owned()); } }
            }
            _ => {}
        }
    }
    // A scripted block at the top of an events file is not an event.
    if section == Section::Events { out.retain(|f| f.id.contains('.')); }
    out
}

pub struct Entry { pub id: String, label: String, search: String, pub path: PathBuf, pub section: Section, pub nth: usize }
type Outline = Vec<Vec<Entry>>;

#[derive(Default)]
struct Dir { dirs: BTreeMap<String, Dir>, files: Vec<String> }
/// Every picture under one root: as a tree to show, and as lower case paths to look up.
#[derive(Default)]
struct Assets { tree: Dir, all: HashSet<String> }

fn outline(game: &Path, mod_root: &Path, vanilla: bool) -> Outline {
    let base = if vanilla { game } else { mod_root };
    let mut found: Vec<(Section, PathBuf, usize, Found)> = vec![];
    for section in Section::ALL {
        for folder in section.folders() {
            let mut files = vec![];
            mapview::files(&base.join(folder), "txt", &mut files);
            files.sort();
            for path in files {
                let Ok(bytes) = fs::read(&path) else { continue };
                for (nth, f) in parse(section, &String::from_utf8_lossy(&bytes)).into_iter().enumerate() { found.push((section, path.clone(), nth, f)); }
            }
        }
    }
    // English names, only for the keys in use. The mod's words win over the game's.
    let mut wanted: HashSet<&str> = HashSet::new();
    for (section, _, _, f) in &found {
        if !matches!(section, Section::Events | Section::Characters) { wanted.insert(&f.id); }
        wanted.extend(f.names.iter().map(String::as_str));
    }
    let mut locs = vec![];
    mapview::files(&game.join("localization/english"), "yml", &mut locs);
    if !vanilla { mapview::files(&mod_root.join("localization"), "yml", &mut locs); }
    let mut words: HashMap<String, String> = HashMap::new();
    for path in locs.iter().filter(|p| p.to_string_lossy().ends_with("_l_english.yml")) {
        let Ok(bytes) = fs::read(path) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        for (key, at, _) in jump::keys(Kind::Localization, &text) {
            if wanted.contains(key) { if let Some(v) = pops::quoted(&text, at) { words.insert(key.to_owned(), text[v].to_owned()); } }
        }
    }
    let mut out: Outline = Section::ALL.iter().map(|_| vec![]).collect();
    for (section, path, nth, f) in &found {
        let word = |k: &String| words.get(k).cloned().unwrap_or_else(|| k.clone());
        let name = match section {
            Section::Events | Section::Characters => f.names.iter().map(word).collect::<Vec<_>>().join(" "),
            _ => word(&f.id),
        };
        let label = if name.is_empty() { f.id.clone() } else if name == f.id || f.id.is_empty() { name } else { format!("{name}  ({})", f.id) };
        let search = format!("{label} {}", f.id).to_lowercase();
        let index = Section::ALL.iter().position(|s| s == section).unwrap_or(0);
        out[index].push(Entry { id: f.id.clone(), label, search, path: path.clone(), section: *section, nth: *nth });
    }
    for list in &mut out { list.sort_by(|a, b| a.search.cmp(&b.search)); }
    out
}

fn walk_assets(dir: &Path, rel: &str, node: &mut Dir, all: &mut HashSet<String>) {
    for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let below = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if p.is_dir() {
            let mut child = Dir::default();
            walk_assets(&p, &below, &mut child, all);
            // Folders without pictures are left out.
            if !child.dirs.is_empty() || !child.files.is_empty() { node.dirs.insert(name, child); }
        } else if p.extension().and_then(|e| e.to_str()).is_some_and(is_picture) {
            all.insert(below.to_lowercase());
            node.files.push(name);
        }
    }
    node.files.sort();
}

pub fn is_picture(ext: &str) -> bool { ["png", "dds", "tga"].iter().any(|x| ext.eq_ignore_ascii_case(x)) }

fn assets(root: &Path) -> Assets {
    let mut a = Assets::default();
    walk_assets(root, "", &mut a.tree, &mut a.all);
    a
}

/// A value made on another thread; the old one stays on screen while a new one is made.
struct Cache<T> { data: Option<T>, task: Option<mpsc::Receiver<T>>, fresh: bool }
impl<T> Default for Cache<T> { fn default() -> Self { Self { data: None, task: None, fresh: false } } }
impl<T: Send + 'static> Cache<T> {
    fn poll(&mut self, ctx: &egui::Context, job: impl FnOnce() -> T + Send + 'static) {
        if let Some(rx) = &self.task {
            match rx.try_recv() {
                Ok(d) => { self.data = Some(d); self.task = None; }
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
                Err(_) => self.task = None,
            }
        }
        if !self.fresh && self.task.is_none() {
            let (tx, rx) = mpsc::channel();
            self.task = Some(rx);
            self.fresh = true;
            ctx.request_repaint();
            std::thread::spawn(move || { let _ = tx.send(job()); });
        }
    }
}

const ROW: f32 = 30.0;

/// One line of a list. `arrow` is `Some(open)` for something that unfolds.
fn row(ui: &mut egui::Ui, depth: usize, arrow: Option<bool>, text: &str, on: bool, copied: bool) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, theme::TEXT);
    let indent = 8.0 + depth as f32 * 16.0 + 16.0;
    let width = (indent + galley.size().x + 24.0).max(ui.available_width());
    let (rect, r) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    if on || r.hovered() { ui.painter().rect_filled(rect, 6.0, if on { theme::CARD } else { theme::HOVER }); }
    if let Some(open) = arrow {
        let c = pos2(rect.left() + indent - 10.0, rect.center().y);
        let points = if open { vec![c + vec2(-5.0, -3.0), c + vec2(5.0, -3.0), c + vec2(0.0, 4.0)] }
            else { vec![c + vec2(-3.0, -5.0), c + vec2(4.0, 0.0), c + vec2(-3.0, 5.0)] };
        ui.painter().add(egui::Shape::convex_polygon(points, theme::MUTED, Stroke::NONE));
    }
    let end = rect.left() + indent + galley.size().x;
    ui.painter().galley(pos2(rect.left() + indent, rect.center().y - galley.size().y / 2.0), galley, theme::TEXT);
    if copied { ui.painter().circle_filled(pos2(end + 10.0, rect.center().y), 3.5, Color32::from_rgb(90, 220, 130)); }
    r.hand()
}

/// The icon strip. Icons are drawn, so they need no font.
pub fn rail(ui: &mut egui::Ui, view: &mut View) {
    for (this, tip) in [(View::Directory, "Directory"), (View::Game, "Game"), (View::Assets, "Assets")] {
        let (rect, r) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
        let on = *view == this;
        if on || r.hovered() { ui.painter().rect_filled(rect, 8.0, if on { theme::CARD } else { theme::HOVER }); }
        let color = if on { theme::ACCENT } else { theme::MUTED };
        let line = Stroke::new(2.0_f32, color);
        let c = rect.center();
        let p = ui.painter();
        let boxed = |x: f32, y: f32, w: f32, h: f32| { p.rect_stroke(Rect::from_min_size(c + vec2(x, y), vec2(w, h)), 2.0, line, StrokeKind::Middle); };
        match this {
            View::Directory => { boxed(-11.0, -5.0, 22.0, 14.0); p.line_segment([c + vec2(-11.0, -9.0), c + vec2(-2.0, -9.0)], line); p.line_segment([c + vec2(-2.0, -9.0), c + vec2(1.0, -5.0)], line); p.line_segment([c + vec2(-11.0, -9.0), c + vec2(-11.0, -5.0)], line); }
            // A branching list, as in an IDE's structure view.
            View::Game => { boxed(-11.0, -10.0, 8.0, 7.0); boxed(3.0, -4.0, 8.0, 7.0); boxed(3.0, 6.0, 8.0, 7.0);
                p.line_segment([c + vec2(-7.0, -3.0), c + vec2(-7.0, 9.0)], line); p.line_segment([c + vec2(-7.0, 0.0), c + vec2(3.0, 0.0)], line); p.line_segment([c + vec2(-7.0, 9.0), c + vec2(3.0, 9.0)], line); }
            View::Assets => { boxed(-11.0, -9.0, 22.0, 18.0); p.circle_filled(c + vec2(-4.0, -3.0), 2.5, color);
                p.line_segment([c + vec2(-9.0, 7.0), c + vec2(1.0, -1.0)], line); p.line_segment([c + vec2(1.0, -1.0), c + vec2(10.0, 7.0)], line); }
        }
        if r.on_hover_text(tip).hand().clicked() { *view = this; }
        ui.add_space(4.0);
    }
}

enum Line<'a> { Root(usize, bool), Section(Section, usize, bool), Entry(&'a Entry), Folder(usize, usize, String, &'a str, bool), File(usize, usize, String, &'a str) }

fn folder_lines<'a>(out: &mut Vec<Line<'a>>, dir: &'a Dir, source: usize, depth: usize, rel: &str, open: &HashSet<String>) {
    let join = |name: &str| if rel.is_empty() { name.to_owned() } else { format!("{rel}/{name}") };
    for (name, child) in &dir.dirs {
        let below = join(name);
        let is_open = open.contains(&format!("{source}:{below}"));
        out.push(Line::Folder(source, depth, below.clone(), name, is_open));
        if is_open { folder_lines(out, child, source, depth + 1, &below, open); }
    }
    for name in &dir.files { out.push(Line::File(source, depth, join(name), name)); }
}

#[derive(Default)]
pub struct Browse {
    pub view: View,
    /// The Game view lists the base game instead of the mod.
    vanilla: bool,
    filter: String,
    open: HashSet<String>,
    selected: String,
    /// Mod first, then base game.
    outlines: [Cache<Outline>; 2], pictures: [Cache<Assets>; 2],
}

impl Browse {
    /// Forgets everything except the chosen view; lists belong to one mod.
    pub fn reset(&mut self) {
        let view = self.view;
        *self = Self::default();
        self.view = view;
    }
    /// The mod's files changed.
    pub fn stale(&mut self) { self.outlines[0].fresh = false; self.pictures[0].fresh = false; }

    /// Draws the Game or Assets view. Returns a definition to open.
    pub fn show(&mut self, ui: &mut egui::Ui, mod_root: &Path, game: Option<&Path>, menu: &mut dyn FnMut(&mut egui::Ui, &Path)) -> Option<&Entry> {
        let Some(game) = game else { ui.label("Game folder not found yet."); return None };
        theme::flat(ui);
        let chosen = if self.view == View::Game { self.game_view(ui, mod_root, game, menu) } else { self.asset_view(ui, mod_root, game, menu); None };
        let (source, section, index) = chosen?;
        self.outlines[source].data.as_ref().and_then(|o| o.get(section)).and_then(|l| l.get(index))
    }

    fn game_view(&mut self, ui: &mut egui::Ui, mod_root: &Path, game: &Path, menu: &mut dyn FnMut(&mut egui::Ui, &Path)) -> Option<(usize, usize, usize)> {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.vanilla, false, "Mod").hand();
            ui.selectable_value(&mut self.vanilla, true, "Vic3").hand();
            if ui.button("Refresh").hand().clicked() { self.outlines.iter_mut().for_each(|c| c.fresh = false); }
        });
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(f32::INFINITY));
        let source = usize::from(self.vanilla);
        let (g, m, vanilla) = (game.to_owned(), mod_root.to_owned(), self.vanilla);
        self.outlines[source].poll(ui.ctx(), move || outline(&g, &m, vanilla));
        let Some(data) = &self.outlines[source].data else { ui.spinner(); return None };
        if self.outlines[source].task.is_some() { ui.spinner(); }
        let want = self.filter.to_lowercase();
        let mut lines = vec![];
        for (i, section) in Section::ALL.into_iter().enumerate() {
            let list: Vec<&Entry> = data[i].iter().filter(|e| e.search.contains(&want)).collect();
            let open = self.open.contains(section.title());
            lines.push(Line::Section(section, list.len(), open));
            if open { lines.extend(list.into_iter().map(Line::Entry)); }
        }
        let (mut toggle, mut select, mut chosen) = (None, None, None);
        egui::ScrollArea::both().id_salt("outline").auto_shrink(false).show_rows(ui, ROW, lines.len(), |ui, range| {
            for line in &lines[range] {
                match line {
                    Line::Section(s, count, open) => if row(ui, 0, Some(*open), &format!("{}  {count}", s.title()), false, false).clicked() { toggle = Some(s.title().to_owned()); },
                    Line::Entry(e) => {
                        let key = format!("{}|{:?}|{}", e.path.display(), e.section, e.nth);
                        let r = row(ui, 1, None, &e.label, self.selected == key, false);
                        if r.clicked() { select = Some(key); }
                        if r.double_clicked() {
                            let s = Section::ALL.iter().position(|s| *s == e.section).unwrap_or(0);
                            chosen = data[s].iter().position(|x| std::ptr::eq(x, *e)).map(|i| (source, s, i));
                        }
                        r.context_menu(|ui| menu(ui, &e.path));
                    }
                    _ => {}
                }
            }
        });
        if let Some(t) = toggle { if !self.open.remove(&t) { self.open.insert(t); } }
        if let Some(s) = select { self.selected = s; }
        chosen
    }

    fn asset_view(&mut self, ui: &mut egui::Ui, mod_root: &Path, game: &Path, menu: &mut dyn FnMut(&mut egui::Ui, &Path)) {
        if ui.button("Refresh").hand().clicked() { self.pictures.iter_mut().for_each(|c| c.fresh = false); }
        let roots = [mod_root, game];
        for (cache, root) in self.pictures.iter_mut().zip(roots) {
            let root = root.to_owned();
            cache.poll(ui.ctx(), move || assets(&root));
        }
        let mut lines = vec![];
        for (source, cache) in self.pictures.iter().enumerate() {
            let open = self.open.contains(&format!("root{source}"));
            lines.push(Line::Root(source, open));
            if let (true, Some(a)) = (open, &cache.data) { folder_lines(&mut lines, &a.tree, source, 1, "", &self.open); }
        }
        if self.pictures.iter().any(|c| c.task.is_some()) { ui.spinner(); }
        let ours = self.pictures[0].data.as_ref();
        let (mut toggle, mut select) = (None, None);
        egui::ScrollArea::both().id_salt("assets").auto_shrink(false).show_rows(ui, ROW, lines.len(), |ui, range| {
            for line in &lines[range] {
                match line {
                    Line::Root(source, open) => {
                        let r = row(ui, 0, Some(*open), ["Mod", "Vic3"][*source], false, false);
                        if r.clicked() { toggle = Some(format!("root{source}")); }
                        r.context_menu(|ui| menu(ui, roots[*source]));
                    }
                    Line::Folder(source, depth, rel, name, open) => {
                        let r = row(ui, *depth, Some(*open), name, false, false);
                        if r.clicked() { toggle = Some(format!("{source}:{rel}")); }
                        r.context_menu(|ui| menu(ui, &roots[*source].join(rel)));
                    }
                    Line::File(source, depth, rel, name) => {
                        let path = roots[*source].join(rel);
                        let copied = *source == 1 && ours.is_some_and(|a| a.all.contains(&rel.to_lowercase()));
                        let key = format!("{source}:{rel}");
                        let r = row(ui, *depth, None, name, self.selected == key, copied);
                        if r.clicked() { select = Some(key); }
                        if r.double_clicked() { let _ = crate::files::reveal(&path); }
                        r.context_menu(|ui| menu(ui, &path));
                    }
                    _ => {}
                }
            }
        });
        if let Some(t) = toggle { if !self.open.remove(&t) { self.open.insert(t); } }
        if let Some(s) = select { self.selected = s; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_definitions() {
        let names = |s, text: &str| parse(s, text).into_iter().map(|f| (f.id, f.names)).collect::<Vec<_>>();
        assert_eq!(names(Section::Laws, "@x = 1\nREPLACE:law_a = { b = { } }\nlaw_b = { }"), [("law_a".to_owned(), vec![]), ("law_b".to_owned(), vec![])]);
        assert_eq!(names(Section::Events, "namespace = a\na.1 = { title = a.1.t option = { title = no } }"), [("a.1".to_owned(), vec!["a.1.t".to_owned()])]);
        let history = "CHARACTERS = { c:GBR ?= { create_character = { first_name = Ann last_name = Lee } } }";
        assert_eq!(names(Section::Characters, history), [("GBR".to_owned(), vec!["Ann".to_owned(), "Lee".to_owned()])]);
    }
}
