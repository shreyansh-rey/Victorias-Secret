//! Background index of definitions in game/ and the open mod, plus a cached folder listing.
use eframe::egui;
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{mpsc, Arc, OnceLock}, time::{Duration, Instant}};

/// Reference prefix (or kind) and the folder that defines it.
const DIRS: [(&str, &str); 14] = [("c", "common/country_definitions"), ("s", "map_data/state_regions"), ("cu", "common/cultures"), ("rel", "common/religions"),
    ("law_type", "common/laws"), ("ig", "common/interest_groups"), ("je", "common/journal_entries"), ("ideology", "common/ideologies"),
    ("amendment", "common/amendments"), ("modifier", "common/static_modifiers"), ("trigger", "common/scripted_triggers"), ("effect", "common/scripted_effects"),
    ("value", "common/script_values"), ("event", "events")];

pub type Defs = HashMap<&'static str, HashSet<String>>;

fn files(dir: &Path, f: &mut dyn FnMut(&Path, &str)) {
    for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() { files(&p, f); }
        else if p.extension().is_some_and(|e| e == "txt" || e == "yml") { if let Ok(b) = fs::read(&p) { f(&p, &String::from_utf8_lossy(&b)); } }
    }
}

/// Game folders the mod's metadata says to ignore.
pub fn replaced(mod_root: &Path) -> Vec<String> {
    let text = fs::read_to_string(mod_root.join(".metadata/metadata.json")).unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    json["game_custom_data"]["replace_paths"].as_array().into_iter().flatten()
        .filter_map(|v| v.as_str()).map(|p| p.trim_matches('/').to_owned()).collect()
}

/// What one file defines.
struct Found { kind: &'static str, folder: &'static str, file: PathBuf, keys: Vec<String> }

fn scan(root: &Path) -> Vec<Found> {
    let mut out = vec![];
    for (kind, folder) in DIRS {
        files(&root.join(folder), &mut |path, text| {
            let mut keys = vec![];
            let mut depth = 0i32;
            for line in text.trim_start_matches('\u{feff}').lines() {
                let code = line.split('#').next().unwrap_or("");
                if depth == 0 { if let Some((k, _)) = code.split_once('=') {
                    // Drops INJECT: / REPLACE: style prefixes.
                    let k = k.trim().rsplit(':').next().unwrap_or("");
                    if !k.is_empty() && !k.starts_with('@') && k != "namespace" { keys.push(k.to_owned()); }
                } }
                depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
            }
            out.push(Found { kind, folder, file: path.strip_prefix(root).unwrap_or(path).to_owned(), keys });
        });
    }
    for folder in ["localization/english", "localization/replace"] {
        files(&root.join(folder), &mut |path, text| {
            let keys = text.lines().filter_map(|l| l.trim().split_once(':')).filter(|(k, _)| !k.starts_with('#')).map(|(k, _)| k.to_owned()).collect();
            out.push(Found { kind: "loc", folder, file: path.strip_prefix(root).unwrap_or(path).to_owned(), keys });
        });
    }
    out
}

/// Game definitions with the mod applied on top.
fn combine(game: &[Found], mod_root: &Path) -> Defs {
    let (ours, dropped) = (scan(mod_root), replaced(mod_root));
    let overridden: HashSet<&Path> = ours.iter().map(|f| f.file.as_path()).collect();
    let mut defs = Defs::new();
    let kept = game.iter().filter(|f| !overridden.contains(f.file.as_path()) && !dropped.iter().any(|d| d == f.folder));
    for f in kept.chain(&ours) { defs.entry(f.kind).or_default().extend(f.keys.iter().cloned()); }
    defs
}

#[derive(Default)]
pub struct Index { pub defs: Option<Arc<Defs>>, pub version: u32, task: Option<mpsc::Receiver<Defs>> }
impl Index {
    pub fn start(&mut self, game: PathBuf, mod_root: PathBuf) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        std::thread::spawn(move || {
            // Game files are read once per run; only the mod is re-read.
            static GAME: OnceLock<Vec<Found>> = OnceLock::new();
            let defs = combine(GAME.get_or_init(|| scan(&game)), &mod_root);
            let _ = tx.send(defs);
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.task else { return };
        match rx.try_recv() {
            Ok(d) => { self.defs = Some(Arc::new(d)); self.version += 1; self.task = None; }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(200)),
            Err(_) => self.task = None,
        }
    }
}

type Listing = Arc<Vec<(PathBuf, bool)>>;
/// Folder contents, re-read at most once a second instead of every frame.
pub fn list(ui: &egui::Ui, dir: &Path) -> Listing {
    let id = egui::Id::new(("dir", dir));
    if let Some((at, l)) = ui.data(|d| d.get_temp::<(Instant, Listing)>(id)) { if at.elapsed() < Duration::from_secs(1) { return l; } }
    let mut items: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| { let p = e.path(); let d = p.is_dir(); (p, d) }).collect();
    items.sort_by_cached_key(|(p, d)| (!d, p.file_name().map(|n| n.to_ascii_lowercase())));
    let l = Arc::new(items);
    ui.data_mut(|d| d.insert_temp(id, (Instant::now(), l.clone())));
    l
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_keys() {
        let root = std::env::temp_dir().join("se_index_test");
        std::fs::create_dir_all(root.join("common/laws")).unwrap();
        std::fs::write(root.join("common/laws/a.txt"), "\u{feff}law_a = {\n group = x\n}\nREPLACE:law_b = { }\n").unwrap();
        let d = super::combine(&[], &root);
        assert!(d["law_type"].contains("law_a") && d["law_type"].contains("law_b") && d["law_type"].len() == 2);
    }
}
