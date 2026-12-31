//! Right hand panel for the clicked state: its name and its pops by culture and religion.
//! A field is applied when it loses focus (Enter or click elsewhere); Escape drops it.
use crate::{pops::{self, Catalog, Dim, Op, State}, theme::{self, Hand}};
use eframe::egui::{self, Color32, RichText};
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::mpsc};

#[derive(PartialEq, Clone)]
enum Field { Name, /// A culture's total, or one religion inside it.
    Size(String, Option<String>) }

/// An edit for the app to carry out on one state.
pub struct Change { pub key: String, pub op: Op }

struct AddForm { dim: Dim, owner: String, culture: String, religion: Option<String>, size: String, find_culture: String, find_religion: String }

#[derive(Default)]
pub struct Inspector {
    key: Option<String>, owners: Vec<(String, String)>, state: State, error: String,
    /// Owner whose pops are shown; `None` shows all.
    owner: Option<String>,
    /// The focused field and what has been typed in it.
    typing: Option<(Field, String)>,
    add: Option<AddForm>,
    pub stale: bool,
    catalog: Catalog, task: Option<mpsc::Receiver<Result<Catalog, String>>>,
}

const TINTS: [Color32; 10] = [theme::ACCENT, Color32::from_rgb(170, 140, 255), Color32::from_rgb(90, 200, 250), Color32::from_rgb(110, 220, 170),
    Color32::from_rgb(255, 184, 108), Color32::from_rgb(240, 230, 120), Color32::from_rgb(200, 120, 90), Color32::from_rgb(120, 140, 220),
    Color32::from_rgb(150, 190, 90), Color32::from_rgb(190, 190, 200)];

/// A readable name for a key with no localization.
pub(crate) fn pretty(id: &str) -> String {
    let spaced: String = id.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// A titled part of the panel that folds away. Starts open.
pub(crate) fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    egui::CollapsingHeader::new(RichText::new(title).strong().size(21.0).color(theme::ACCENT)).id_salt(title).default_open(true).show(ui, body);
}

pub(crate) fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    // The outline keeps very dark colours visible.
    ui.painter().rect(dot, 3.0, color, egui::Stroke::new(1.0_f32, theme::MUTED), egui::StrokeKind::Outside);
}

pub(crate) fn percent(ui: &mut egui::Ui, part: u64, whole: u64) {
    ui.label(RichText::new(format!("{:.1}%", part as f64 * 100.0 / whole.max(1) as f64)).color(theme::MUTED));
}

pub(crate) fn pie(ui: &mut egui::Ui, parts: &[(Color32, u64)]) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(170.0, 170.0), egui::Sense::hover());
    let total: u64 = parts.iter().map(|p| p.1).sum();
    let (c, r) = (rect.center(), 82.0);
    if total == 0 { ui.painter().circle_filled(c, r, theme::CARD); return; }
    let mut mesh = egui::Mesh::default();
    let mut from = -std::f32::consts::FRAC_PI_2;
    for &(color, n) in parts {
        let sweep = n as f32 / total as f32 * std::f32::consts::TAU;
        let steps = (sweep / 0.05).ceil().max(1.0) as u32;
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(c, color);
        for s in 0..=steps { mesh.colored_vertex(c + egui::Vec2::angled(from + sweep * s as f32 / steps as f32) * r, color); }
        for s in 0..steps { mesh.add_triangle(base, base + 1 + s, base + 2 + s); }
        from += sweep;
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

pub(crate) fn pick(ui: &mut egui::Ui, salt: &str, find: &mut String, chosen: &str, items: &[(String, String)]) -> Option<String> {
    ui.add(egui::TextEdit::singleline(find).hint_text("Search").desired_width(230.0));
    let want = find.to_lowercase();
    let mut picked = None;
    egui::ScrollArea::vertical().id_salt(salt).max_height(260.0).min_scrolled_height(260.0).auto_shrink(false).show(ui, |ui| {
        for (id, name) in items.iter().filter(|(id, name)| id.contains(&want) || name.to_lowercase().contains(&want)) {
            if ui.selectable_label(id == chosen, name).hand().clicked() { picked = Some(id.clone()); }
        }
    });
    picked
}

impl Inspector {
    pub fn selected(&self) -> Option<&str> { self.key.as_deref() }
    pub fn close(&mut self) -> Option<Change> { let c = self.flush(); self.key = None; self.add = None; c }
    /// Loads culture and religion lists in the background.
    pub fn start(&mut self, game: PathBuf, mod_root: PathBuf) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        std::thread::spawn(move || { let _ = tx.send(pops::catalog(&game, &mod_root)); });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.task else { return };
        match rx.try_recv() {
            Ok(Ok(c)) => { self.catalog = c; self.task = None; }
            Ok(Err(e)) => { self.error = e; self.task = None; }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(_) => self.task = None,
        }
    }
    /// Shows another state. Returns what was still being typed for the old one.
    pub fn select(&mut self, key: String, owners: Vec<(String, String)>, clicked: Option<String>) -> Option<Change> {
        let change = self.flush();
        self.key = Some(key);
        // In a split state, start with the owner of the part clicked.
        self.owner = clicked.filter(|_| owners.len() > 1);
        self.owners = owners;
        self.add = None;
        self.stale = true;
        change
    }
    fn flush(&mut self) -> Option<Change> {
        let (field, typed) = self.typing.take()?;
        let key = self.key.clone()?;
        let op = match field {
            Field::Name => (typed != self.state.name).then_some(Op::Rename(typed))?,
            Field::Size(culture, religion) => {
                let size: u64 = typed.trim().replace([',', ' '], "").parse().ok()?;
                let now = match &religion {
                    None => self.group(Dim::Culture, None).into_iter().find(|t| t.0 == culture),
                    Some(r) => self.group(Dim::Religion, Some(&culture)).into_iter().find(|t| t.0 == *r),
                };
                (now.map(|t| t.1) != Some(size)).then_some(Op::Resize { culture, religion, size, owner: self.owner.clone() })?
            }
        };
        Some(Change { key, op })
    }
    pub fn state(&self) -> &State { &self.state }
    pub fn cultures(&self) -> &pops::Cultures { &self.catalog.cultures }
    pub fn culture_ids(&self) -> impl Iterator<Item = &String> { self.catalog.cultures.keys() }
    pub fn reload(&mut self, game: &Path, mod_root: &Path) {
        self.stale = false;
        let Some(key) = &self.key else { return };
        match pops::load(game, mod_root, key) {
            Ok(s) => { self.state = s; self.error.clear(); }
            Err(e) => { self.state = State { key: key.clone(), name: key.clone(), ..Default::default() }; self.error = e; }
        }
    }
    /// Size per culture or religion of the shown owner, largest first; `only` keeps one culture's pops.
    fn group(&self, dim: Dim, only: Option<&str>) -> Vec<(String, u64)> {
        let mut map: BTreeMap<&str, u64> = BTreeMap::new();
        for p in self.state.sources.iter().flat_map(|s| &s.pops).filter(|p| self.owner.as_ref().is_none_or(|o| p.owner == *o)).filter(|p| only.is_none_or(|c| p.culture == c)) {
            let id = match dim { Dim::Culture => &p.culture, Dim::Religion => pops::religion_of(p, &self.catalog.cultures) };
            *map.entry(id).or_default() += p.size;
        }
        let mut v: Vec<(String, u64)> = map.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        v
    }
    pub(crate) fn name(&self, id: &str) -> String { self.catalog.names.get(id).cloned().unwrap_or_else(|| pretty(id)) }

    fn field(&mut self, ui: &mut egui::Ui, field: Field, current: &str, width: f32, size: f32) -> Option<Change> {
        let mine = self.typing.as_ref().is_some_and(|t| t.0 == field);
        let mut text = if mine { self.typing.as_ref().map_or_else(String::new, |t| t.1.clone()) } else { current.to_owned() };
        let id = egui::Id::new(("inspect", &self.key, &self.owner, match &field { Field::Name => "name".to_owned(), Field::Size(c, r) => format!("{c}/{r:?}") }));
        let r = ui.add(egui::TextEdit::singleline(&mut text).id(id).font(egui::FontId::proportional(size)).desired_width(width));
        if r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) { self.typing = None; return None; }
        let mut change = None;
        if r.has_focus() || r.changed() {
            if !mine { change = self.flush(); }
            self.typing = Some((field, text));
        } else if mine {
            self.typing = Some((field, text));
            change = self.flush();
        }
        change
    }

    pub(crate) fn color(&self, dim: Dim, id: &str) -> Color32 {
        let colors = if dim == Dim::Culture { &self.catalog.culture_colors } else { &self.catalog.religion_colors };
        // A spare tint for entries without a colour.
        colors.get(id).map_or_else(|| TINTS[id.bytes().map(usize::from).sum::<usize>() % TINTS.len()], |c| Color32::from_rgb(c[0], c[1], c[2]))
    }

    /// Pie chart and the add button.
    fn header(&mut self, ui: &mut egui::Ui, dim: Dim, totals: &[(String, u64)]) {
        let parts: Vec<(Color32, u64)> = totals.iter().map(|t| (self.color(dim, &t.0), t.1)).collect();
        ui.horizontal_top(|ui| {
            pie(ui, &parts);
            if ui.button("+").hand().on_hover_text(if dim == Dim::Culture { "Add culture" } else { "Add religion" }).clicked() {
                let largest = self.group(Dim::Culture, None).first().map_or(String::new(), |c| c.0.clone());
                let owner = self.owner.clone().or_else(|| self.owner_choices().first().cloned()).unwrap_or_default();
                self.add = Some(AddForm { dim, owner, culture: if dim == Dim::Religion { largest } else { String::new() }, religion: None,
                    size: "1000".into(), find_culture: String::new(), find_religion: String::new() });
            }
        });
        if totals.is_empty() { ui.label(RichText::new("No pops").color(theme::MUTED)); }
    }

    fn cultures_section(&mut self, ui: &mut egui::Ui, out: &mut Vec<Change>) {
        let totals = self.group(Dim::Culture, None);
        self.header(ui, Dim::Culture, &totals);
        let sum: u64 = totals.iter().map(|t| t.1).sum();
        for (id, n) in &totals {
            ui.horizontal(|ui| {
                swatch(ui, self.color(Dim::Culture, id));
                ui.add_sized(egui::vec2(150.0, 24.0), egui::Label::new(self.name(id)).truncate());
                out.extend(self.field(ui, Field::Size(id.clone(), None), &n.to_string(), 100.0, 18.0));
                percent(ui, *n, sum);
            });
        }
    }

    /// Religion totals for the chart, then each culture with the religions its pops follow.
    fn religions_section(&mut self, ui: &mut egui::Ui, out: &mut Vec<Change>) {
        let totals = self.group(Dim::Religion, None);
        self.header(ui, Dim::Religion, &totals);
        let sum: u64 = totals.iter().map(|t| t.1).sum();
        for (id, n) in &totals {
            ui.horizontal(|ui| {
                swatch(ui, self.color(Dim::Religion, id));
                ui.add_sized(egui::vec2(150.0, 24.0), egui::Label::new(self.name(id)).truncate());
                ui.label(n.to_string());
                percent(ui, *n, sum);
            });
        }
        for (culture, whole) in self.group(Dim::Culture, None) {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                swatch(ui, self.color(Dim::Culture, &culture));
                ui.label(RichText::new(self.name(&culture)).strong());
            });
            for (religion, n) in self.group(Dim::Religion, Some(&culture)) {
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    swatch(ui, self.color(Dim::Religion, &religion));
                    ui.add_sized(egui::vec2(128.0, 24.0), egui::Label::new(self.name(&religion)).truncate());
                    out.extend(self.field(ui, Field::Size(culture.clone(), Some(religion.clone())), &n.to_string(), 100.0, 18.0));
                    percent(ui, n, whole);
                });
            }
        }
    }
    /// Owners of the state on the map, then any others its pops name.
    fn owner_choices(&self) -> Vec<String> {
        let mut v: Vec<String> = self.owners.iter().map(|o| o.0.clone()).collect();
        for p in self.state.sources.iter().flat_map(|s| &s.pops) { if !p.owner.is_empty() && !v.contains(&p.owner) { v.push(p.owner.clone()); } }
        v
    }

    fn owner_label(&self, tag: &str) -> String {
        self.owners.iter().find(|o| o.0 == tag).map_or_else(|| tag.to_owned(), |o| format!("{} ({tag})", o.1))
    }
    /// Dropdown for split states. Returns what was being typed for the owner left behind.
    fn owner_picker(&mut self, ui: &mut egui::Ui) -> Option<Change> {
        let choices = self.owner_choices();
        if choices.len() < 2 { self.owner = None; return None; }
        let mut picked = self.owner.clone();
        ui.label("Owner");
        egui::ComboBox::from_id_salt("inspect_owner").width(330.0).truncate()
            .selected_text(picked.as_deref().map_or_else(|| "All owners".to_owned(), |t| self.owner_label(t)))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut picked, None, "All owners").hand();
                for tag in &choices { ui.selectable_value(&mut picked, Some(tag.clone()), self.owner_label(tag)).hand(); }
            }).response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if picked == self.owner { return None; }
        let change = self.flush();
        self.owner = picked;
        change
    }

    fn add_window(&mut self, ctx: &egui::Context) -> Option<Change> {
        let mut form = self.add.take()?;
        let cultures: Vec<(String, String)> = self.catalog.cultures.keys().map(|c| (c.clone(), self.name(c))).collect();
        let religions: Vec<(String, String)> = self.catalog.religions.iter().map(|r| (r.clone(), self.name(r))).collect();
        let owners = self.owner_choices();
        let size: u64 = form.size.trim().parse().unwrap_or(0);
        let ready = !form.culture.is_empty() && size > 0 && (form.dim == Dim::Culture || form.religion.is_some());
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new("add_pop".into()).show(ctx, |ui| {
            ui.set_width(540.0);
            ui.heading(if form.dim == Dim::Culture { "Add culture" } else { "Add religion" });
            if self.task.is_some() { ui.label("Still reading cultures and religions"); }
            ui.columns(2, |c| {
                c[0].label("Culture");
                if let Some(x) = pick(&mut c[0], "cultures", &mut form.find_culture, &form.culture, &cultures) { form.culture = x; }
                c[1].label("Religion");
                if form.dim == Dim::Culture && c[1].selectable_label(form.religion.is_none(), "Culture's own").hand().clicked() { form.religion = None; }
                if let Some(x) = pick(&mut c[1], "religions", &mut form.find_religion, form.religion.as_deref().unwrap_or(""), &religions) { form.religion = Some(x); }
            });
            ui.horizontal(|ui| { ui.label("Size"); ui.add(egui::TextEdit::singleline(&mut form.size).desired_width(140.0)); });
            if owners.len() > 1 {
                ui.horizontal_wrapped(|ui| { ui.label("Owner"); for o in &owners { if ui.selectable_label(form.owner == *o, self.owner_label(o)).hand().clicked() { form.owner = o.clone(); } } });
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(ready, |ui| ok = theme::main_button(ui, "Add"));
                cancel = ui.button("Cancel").hand().clicked();
            });
        });
        if cancel || modal.should_close() { return None; }
        if ok {
            let key = self.key.clone()?;
            return Some(Change { key, op: Op::Add { owner: form.owner, culture: form.culture, religion: form.religion, size } });
        }
        self.add = Some(form);
        None
    }

    /// The panel. Returns the edits made this frame.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<Change> {
        let mut out = vec![];
        let Some(key) = self.key.clone() else { return out };
        let mut close = false;
        let frame = egui::Frame::new().fill(theme::SURFACE).inner_margin(12.0);
        egui::SidePanel::right("inspector").frame(frame).resizable(false).exact_width(400.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Inspector").color(theme::MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = ui.button("×").hand().clicked());
            });
            egui::ScrollArea::vertical().id_salt("inspector_scroll").auto_shrink(false).show(ui, |ui| {
                let name = self.state.name.clone();
                out.extend(self.field(ui, Field::Name, &name, 360.0, 26.0));
                ui.label(RichText::new(&key).color(theme::MUTED));
                if !self.error.is_empty() { ui.colored_label(theme::ACCENT, &self.error); }
                out.extend(self.owner_picker(ui));
                ui.label(RichText::new("Ctrl + click a province on the map to move it into this state.").color(theme::MUTED));
                section(ui, "Cultures", |ui| self.cultures_section(ui, &mut out));
                section(ui, "Religions", |ui| self.religions_section(ui, &mut out));
            });
        });
        out.extend(self.add_window(ctx));
        if close { out.extend(self.close()); }
        out
    }
}
