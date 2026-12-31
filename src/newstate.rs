//! "New State": the dialog, the cache of state ids in use, and the files a new state needs.
//! A new state gets its own files in the mod, so nothing of the game is copied for it.
use crate::{entity::{self, bare, kid}, pops::{self, Write}, theme::{self, Hand}};
use eframe::egui::{self, RichText};
use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::mpsc};

const REGIONS: &str = "map_data/state_regions";
const FILE: &str = "map_data/state_regions/zz_secret_editor_states.txt";
const NAMES: &str = "localization/english/map/zz_secret_editor_states_l_english.yml";

pub struct Request { pub name: String, pub key: String, pub id: u32, pub provinces: Vec<String> }

struct Form { name: String, key: String, id: String, provinces: String, key_typed: bool, id_typed: bool, error: String }

#[derive(Default)]
pub struct NewState { form: Option<Form>, used: Option<BTreeSet<u32>>, task: Option<mpsc::Receiver<BTreeSet<u32>>> }

/// Every `id` of the state region files in force.
pub fn used_ids(game: &Path, mod_root: &Path) -> BTreeSet<u32> {
    entity::docs(game, mod_root, REGIONS).iter().flat_map(|d| &d.nodes)
        .filter_map(|n| kid(n, "id")).filter_map(|id| id.value.parse().ok()).collect()
}

fn lowest(used: &BTreeSet<u32>) -> u32 { (1..u32::MAX).find(|n| !used.contains(n)).unwrap_or(u32::MAX) }

/// `STATE_` and the name in capitals.
fn key_for(name: &str) -> String {
    let words: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { ' ' }).collect();
    format!("STATE_{}", words.split_whitespace().collect::<Vec<_>>().join("_"))
}

impl NewState {
    /// Reads the ids in use, in the background.
    pub fn scan(&mut self, game: &Path, mod_root: &Path) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        let (g, m) = (game.to_owned(), mod_root.to_owned());
        std::thread::spawn(move || { let _ = tx.send(used_ids(&g, &m)); });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.task else { return };
        match rx.try_recv() {
            Ok(ids) => { self.used = Some(ids); self.task = None; }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(_) => self.task = None,
        }
    }
    pub fn open(&mut self) {
        self.form = Some(Form { name: String::new(), key: "STATE_".into(), id: String::new(), provinces: String::new(), key_typed: false, id_typed: false, error: String::new() });
    }
    pub fn close(&mut self) { self.form = None; }
    pub fn fail(&mut self, error: String) { if let Some(f) = &mut self.form { f.error = error; } }

    /// The dialog. Returns what to create when Create is pressed; it stays open until `close`.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Request> {
        let free = self.used.as_ref().map(lowest);
        let form = self.form.as_mut()?;
        if !form.id_typed { form.id = free.map_or_else(String::new, |n| n.to_string()); }
        let (mut create, mut cancel) = (false, false);
        let modal = egui::Modal::new("new_state".into()).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading("New State");
            ui.label("State Name");
            if ui.add(egui::TextEdit::singleline(&mut form.name).desired_width(f32::INFINITY)).changed() && !form.key_typed { form.key = key_for(&form.name); }
            ui.label("Localization Key");
            form.key_typed |= ui.add(egui::TextEdit::singleline(&mut form.key).hint_text("STATE_NAME").desired_width(f32::INFINITY)).changed();
            ui.label("State ID");
            form.id_typed |= ui.add(egui::TextEdit::singleline(&mut form.id).hint_text("1234").desired_width(160.0)).changed();
            ui.label("Provinces (optional)");
            ui.add(egui::TextEdit::multiline(&mut form.provinces).hint_text("x000000 x111111").desired_rows(3).desired_width(f32::INFINITY));
            if !form.error.is_empty() { ui.label(RichText::new(&form.error).color(theme::ACCENT)); }
            ui.horizontal(|ui| {
                create = theme::main_button(ui, "Create");
                cancel = ui.button("Cancel").hand().clicked();
            });
        });
        if cancel || modal.should_close() { self.form = None; return None; }
        if !create { return None; }
        let Ok(id) = form.id.trim().parse::<u32>() else { form.error = "State ID must be a whole number.".into(); return None };
        let provinces = form.provinces.split(|c: char| c.is_whitespace() || c == ',' || c == '"').filter(|p| !p.is_empty()).map(str::to_owned).collect();
        Some(Request { name: form.name.trim().to_owned(), key: form.key.trim().to_owned(), id, provinces })
    }
}

/// `x` and six hexadecimal digits, in capitals.
fn province_id(p: &str) -> Option<String> {
    let digits = p.strip_prefix(['x', 'X'])?;
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("x{}", digits.to_ascii_uppercase()))
}

fn definition(key: &str, id: u32) -> String {
    let lines = [format!("{key} = {{"), format!("    id = {id}")];
    let rest = ["    # subsistence_building = ", "    provinces = { }", "    traits = { }", "    # city = ", "    # farm = ", "    # mine = ", "    # wood = ",
        "    arable_land = 0", "    arable_resources = { }", "    capped_resources = { }", "}"];
    lines.iter().map(String::as_str).chain(rest).map(|l| format!("{l}\n")).collect()
}

/// Checks everything, then returns the definition and name files. Provinces are moved in afterwards.
pub fn plan(game: &Path, mod_root: &Path, r: &Request) -> Result<(Vec<Write>, Vec<String>), String> {
    if r.name.is_empty() || r.name.contains(['"', '\n', '\r']) { return Err("Give a state name without quotes.".into()); }
    let rest = r.key.strip_prefix("STATE_").unwrap_or("");
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { return Err("The key must look like STATE_NAME.".into()); }
    // Read afresh: an id or key must never repeat.
    let docs = entity::docs(game, mod_root, REGIONS);
    if docs.iter().flat_map(|d| &d.nodes).any(|n| bare(&n.key) == r.key) { return Err(format!("{} already exists.", r.key)); }
    let used = used_ids(game, mod_root);
    if r.id == 0 || used.contains(&r.id) { return Err(format!("ID {} is taken. Lowest free: {}.", r.id, lowest(&used))); }

    let mut provinces = vec![];
    for p in &r.provinces {
        let id = province_id(p).ok_or_else(|| format!("{p} is not a province id like x000000."))?;
        if !provinces.contains(&id) { provinces.push(id); }
    }
    // No state may be emptied, and sea stays sea. Checked before anything is written.
    let mut taken: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for d in &docs {
        let sea = d.path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("99_seas"));
        for n in &d.nodes {
            let Some(list) = kid(n, "provinces") else { continue };
            let count = list.kids.iter().filter(|k| provinces.iter().any(|p| p.eq_ignore_ascii_case(&k.value))).count();
            if count == 0 { continue; }
            if sea { return Err("Sea provinces cannot be used.".into()); }
            taken.insert(bare(&n.key), (count, list.kids.len()));
        }
    }
    if let Some((state, _)) = taken.iter().find(|t| t.1 .0 >= t.1 .1) { return Err(format!("That would take every province of {state}.")); }

    let file = mod_root.join(FILE);
    let mut text = if file.exists() { pops::read(&file)? } else { String::new() };
    if !text.is_empty() && !text.ends_with('\n') { text.push('\n'); }
    text += &definition(&r.key, r.id);
    let names = mod_root.join(NAMES);
    let mut words = if names.exists() { pops::read(&names)? } else { "l_english:\n".into() };
    if !words.ends_with('\n') { words.push('\n'); }
    words += &format!(" {}: \"{}\"\n", r.key, r.name);
    Ok((vec![Write { path: file, text }, Write { path: names, text: words }], provinces))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_never_repeat() {
        let root = std::env::temp_dir().join("se_newstate_test");
        let _ = std::fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        std::fs::create_dir_all(game.join(REGIONS)).unwrap();
        std::fs::write(game.join(REGIONS).join("a.txt"), "STATE_A = { id = 1 provinces = { \"x000001\" } }\nSTATE_C = { id = 3 }\n").unwrap();
        let request = |id, provinces: &[&str]| Request { name: "Bee".into(), key: key_for("Bee"), id, provinces: provinces.iter().map(|p| p.to_string()).collect() };
        assert_eq!(lowest(&used_ids(&game, &ours)), 2);
        assert!(plan(&game, &ours, &request(3, &[])).is_err());
        assert!(plan(&game, &ours, &request(2, &["x000001"])).is_err());
        let (w, _) = plan(&game, &ours, &request(2, &[])).unwrap();
        assert!(w[0].text.starts_with("STATE_BEE = {\n    id = 2\n"));
        assert_eq!(w[1].text, "l_english:\n STATE_BEE: \"Bee\"\n");
    }
}
