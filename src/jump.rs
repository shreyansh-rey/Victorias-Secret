//! Reverse index: which file holds each state's pops, owners, name and strategic region.
//! Built in the background with the same override rules as the map.
use crate::{index, mapview};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::mpsc};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind { Pops, Localization, Owners, Region }
impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Pops, Kind::Localization, Kind::Owners, Kind::Region];
    pub fn label(self) -> &'static str {
        match self { Kind::Pops => "Pops", Kind::Localization => "Localization", Kind::Owners => "Owners", Kind::Region => "Strategic Region" }
    }
    fn folder(self) -> &'static str {
        match self { Kind::Pops => "common/history/pops", Kind::Localization => "localization", Kind::Owners => "common/history/states", Kind::Region => "common/strategic_regions" }
    }
}

/// True if a change at `path` inside the mod can move an entry.
pub fn affects(mod_root: &Path, path: &Path) -> bool { mapview::under(mod_root, path, &Kind::ALL.map(Kind::folder)) }

/// Every key a text defines for `kind`, with its byte offset and length.
pub(crate) fn keys(kind: Kind, text: &str) -> impl Iterator<Item = (&str, usize, usize)> {
    let word = |c: char| c.is_alphanumeric() || "_:".contains(c);
    let mut at = 0;
    text.split_inclusive('\n').flat_map(move |line| {
        let start = at;
        at += line.len();
        let mut found = vec![];
        if kind == Kind::Localization {
            let trimmed = line.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if let Some((key, _)) = trimmed.split_once(':') {
                let key = key.trim_end();
                if !key.starts_with('#') && !key.contains([' ', '"']) { found.push((key, start + line.len() - trimmed.len(), key.len())); }
            }
        } else {
            let code = line.split('#').next().unwrap_or("");
            let mut from = 0;
            for token in code.split(|c| !word(c)) {
                let key = if kind == Kind::Region { Some(token) } else { token.strip_prefix("s:") };
                if let Some(key) = key.filter(|k| !k.is_empty()) { found.push((key, start + from, token.len())); }
                from += token.len() + code[from + token.len()..].chars().next().map_or(0, char::len_utf8);
            }
        }
        found
    })
}

/// Character position and length of the entry for `key`, as the editor counts them.
pub fn locate(kind: Kind, text: &str, key: &str) -> Option<(usize, usize)> {
    let (_, byte, len) = keys(kind, text).find(|k| k.0 == key)?;
    Some((text[..byte].chars().count(), text[byte..byte + len].chars().count()))
}

/// Files of one folder in load order: a later one wins.
pub(crate) fn ordered(game: &Path, mod_root: &Path, kind: Kind) -> Vec<PathBuf> {
    let (dir, ext) = (kind.folder(), if kind == Kind::Localization { "yml" } else { "txt" });
    let (mut base, mut ours) = (vec![], vec![]);
    if !index::replaced(mod_root).iter().any(|p| p == dir) { mapview::files(&game.join(dir), ext, &mut base); }
    mapview::files(&mod_root.join(dir), ext, &mut ours);
    base.retain(|p| !ours.iter().any(|o| o.file_name() == p.file_name()));
    base.sort();
    ours.sort();
    let mut all: Vec<PathBuf> = base.into_iter().chain(ours).collect();
    if kind == Kind::Localization {
        all.retain(|p| p.to_string_lossy().ends_with("_l_english.yml"));
        // `replace` folders beat everything; then the mod; then files in `map`. The sort keeps the rest in order.
        let inside = |p: &Path, name: &str| p.components().any(|c| c.as_os_str() == name);
        all.sort_by_key(|p| (inside(p, "replace"), p.starts_with(mod_root), inside(p, "map")));
    }
    all
}

type Table = HashMap<(Kind, String), PathBuf>;

fn build(game: &Path, mod_root: &Path) -> Table {
    let mut table = Table::new();
    for kind in Kind::ALL {
        for path in ordered(game, mod_root, kind) {
            let Ok(bytes) = fs::read(&path) else { continue };
            for (key, ..) in keys(kind, &String::from_utf8_lossy(&bytes)) { table.insert((kind, key.to_owned()), path.clone()); }
        }
    }
    table
}

#[derive(Default)]
pub struct Jumps { table: Table, task: Option<mpsc::Receiver<Table>> }
impl Jumps {
    /// (Re)builds the index. The old one answers until the new one is ready, unless it is for another mod.
    pub fn start(&mut self, game: PathBuf, mod_root: PathBuf) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        std::thread::spawn(move || { let _ = tx.send(build(&game, &mod_root)); });
    }
    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        let Some(rx) = &self.task else { return };
        match rx.try_recv() {
            Ok(t) => { self.table = t; self.task = None; }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(_) => self.task = None,
        }
    }
    pub fn busy(&self) -> bool { self.task.is_some() }
    pub fn get(&self, kind: Kind, key: &str) -> Option<&Path> { self.table.get(&(kind, key.to_owned())).map(PathBuf::as_path) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_entries_with_mod_on_top() {
        let root = std::env::temp_dir().join("se_jump_test");
        let _ = fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        let write = |base: &Path, file: &str, text: &str| {
            let p = base.join(file);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        write(&game, "common/history/pops/a.txt", "POPS = {\n # s:STATE_A\n s:STATE_AB = { }\n s:STATE_A = { }\n}\n");
        write(&game, "common/history/states/s.txt", "s:STATE_A = { }");
        write(&ours, "common/history/states/s.txt", "s:STATE_B = { }");
        write(&game, "common/strategic_regions/r.txt", "region_x = { states = { STATE_A } }");
        write(&game, "localization/english/map/states_l_english.yml", "\u{feff}l_english:\n STATE_A:0 \"A\"\n");
        write(&ours, "localization/english/replace/x_l_english.yml", "l_english:\n STATE_A: \"Mine\"\n");
        let t = build(&game, &ours);
        let at = |k, s: &str| t.get(&(k, s.to_owned())).cloned();
        assert_eq!(at(Kind::Pops, "STATE_A"), Some(game.join("common/history/pops/a.txt")));
        // The mod's file of the same name hides the game's.
        assert_eq!(at(Kind::Owners, "STATE_A"), None);
        assert_eq!(at(Kind::Owners, "STATE_B"), Some(ours.join("common/history/states/s.txt")));
        assert_eq!(at(Kind::Region, "STATE_A"), Some(game.join("common/strategic_regions/r.txt")));
        assert_eq!(at(Kind::Localization, "STATE_A"), Some(ours.join("localization/english/replace/x_l_english.yml")));

        let text = "é # s:STATE_A\n s:STATE_AB = { }\n s:STATE_A = { }";
        let (from, len) = locate(Kind::Pops, text, "STATE_A").unwrap();
        assert_eq!(text.chars().skip(from).take(len).collect::<String>(), "s:STATE_A");
        assert!(from > 30);
        assert_eq!(locate(Kind::Localization, "l_english:\n STATE_A: \"x\"", "STATE_A"), Some((12, 7)));
    }
}
