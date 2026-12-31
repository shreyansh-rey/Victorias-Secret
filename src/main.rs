#![windows_subsystem = "windows"]
mod launcher;
mod theme;
mod schema;
mod script;
mod files;
mod terminal;
mod squiggle;
mod complete;
mod index;
mod finder;
mod mapview;
mod find;
mod output;
mod multi;
mod dock;
mod jump;
mod pops;
mod inspector;
mod browse;
mod entity;
mod transfer;
mod newstate;

use theme::Hand;

use eframe::egui::{self, text::LayoutJob, Color32, FontFamily, FontId, RichText};
use std::{fs, path::{Path, PathBuf}};

const BOM: &str = "\u{feff}";
const TAGS: &str = "Total Conversion,Historical,Alternative History,Expansion,Map,Gameplay,Balance,Diplomacy,Economy and Buildings,Trade,Warfare,Laws,Interest Groups,Pops,Technologies,Cultures and Religions,Events,Journal Entries,Characters,Flags,Graphics,Interface,Audio,Music,Fixes,Utilities,Translation";
const PATHS: &str = "common/journal_entries,events/russia_events,events/japan_events,events/india_events,events/iberia_events,events/brazil,events/balkans_events,events/american_civil_war,events/soi_events,events/tech_events,events,common/on_actions";

struct Tab { path: PathBuf, text: String, saved: String, bom: bool, crlf: bool, game: bool }
impl Tab { fn dirty(&self) -> bool { self.text != self.saved } }

struct Form { name: String, id: String, version: String, desc: String, mp: bool, tags: Vec<bool>, paths: Vec<bool> }
impl Default for Form {
    fn default() -> Self {
        Self { name: String::new(), id: String::new(), version: "0.1.0".into(), desc: String::new(), mp: true,
            tags: vec![false; TAGS.split(',').count()], paths: vec![false; PATHS.split(',').count()] }
    }
}

enum Screen { Hub, Create, Editor }
struct App { screen: Screen, form: Form, mods: Vec<launcher::Mod>, playsets: Vec<launcher::Playset>, picker: Option<(String, Vec<String>)>, finder: finder::Finder, map: mapview::MapView, map_on: bool, dock: dock::Dock, inspector: inspector::Inspector, browse: browse::Browse, browse_stale: bool, entity: entity::Entity, newstate: newstate::NewState, jumps: jump::Jumps, goto: Option<(PathBuf, usize, usize)>, find: find::Find, output: output::Output, multi: multi::Multi, chosen: Option<String>, root: PathBuf, name: String,
    tabs: Vec<Tab>, cur: usize, new_file: Option<(PathBuf, &'static str, String)>, discard: Option<usize>, msg: String, lint: script::Panel, index: index::Index, complete: complete::Complete, files: files::Files }

fn mod_name(root: &Path) -> String {
    fs::read_to_string(root.join(".metadata/metadata.json")).ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches(BOM)).ok())
        .and_then(|v| v["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| root.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

impl App {
    fn new() -> Self {
        let mut app = Self { screen: Screen::Hub, form: Form::default(), mods: vec![], playsets: vec![], picker: None, finder: finder::Finder::start(), map: Default::default(), map_on: true, dock: Default::default(), inspector: Default::default(), browse: Default::default(), browse_stale: false, entity: Default::default(), newstate: Default::default(), jumps: Default::default(), goto: None, find: Default::default(), output: Default::default(), multi: Default::default(), chosen: None,
            root: PathBuf::new(), name: String::new(), tabs: vec![], cur: 0, new_file: None, discard: None, msg: String::new(), lint: Default::default(), index: Default::default(), complete: Default::default(), files: Default::default() };
        app.refresh();
        app
    }
    fn refresh(&mut self) {
        self.screen = Screen::Hub;
        self.mods = launcher::scan();
        self.playsets.clear();
        match launcher::sync(&mut self.mods).and_then(|()| launcher::playsets()) {
            Ok(p) => {
                // Keep the playset picked on the start screen, even after Launch Mod.
                if !p.iter().any(|x| Some(&x.id) == self.chosen.as_ref()) {
                    self.chosen = p.iter().find(|x| x.active).map(|x| x.id.clone());
                }
                self.playsets = p;
            }
            Err(e) => self.msg = format!("launcher-v2.sqlite: {e}. Run Paradox launcher once, close it, press Refresh."),
        }
    }
    fn activate(&mut self, id: &str) -> bool {
        let done = launcher::activate(id);
        match &done {
            Ok(()) => { for p in &mut self.playsets { p.active = p.id == id; } self.msg.clear(); }
            Err(e) => self.msg = format!("Playset not applied: {e}"),
        }
        done.is_ok()
    }
    /// Launches with the playset picked on the start screen.
    fn play(&mut self) {
        if let Some(id) = self.chosen.clone() {
            if !self.activate(&id) { return; }
        }
        self.start();
    }
    fn start(&mut self) {
        let Some(root) = &self.finder.root else { return };
        self.msg = match launcher::launch(&root.join("binaries").join("victoria3.exe")) {
            Ok(()) => String::new(),
            Err(e) => format!("Cannot start game: {e}"),
        };
    }
    /// Seals open files, then launches the playset named after this mod, creating it if missing.
    fn launch_mod(&mut self) {
        let shown = self.cur;
        for i in 0..self.tabs.len() {
            if self.tabs[i].dirty() {
                self.cur = i;
                self.save();
                if self.tabs[i].dirty() { return; }
            }
        }
        self.cur = shown;
        let (root, name) = (self.root.clone(), self.name.clone());
        self.launch_only(&root, &name);
    }
    /// Launches the playset named after a mod, creating it with just that mod if missing.
    fn launch_only(&mut self, root: &Path, name: &str) {
        let root = root.to_string_lossy().to_lowercase();
        let found = self.mods.iter().find(|m| !m.id.is_empty() && m.path.to_string_lossy().to_lowercase() == root);
        let Some(mod_id) = found.map(|m| m.id.clone()) else {
            self.msg = "Mod not in launcher database. It must be in the mod folder.".into();
            return;
        };
        let existing = self.playsets.iter().find(|p| p.name == name).map(|p| p.id.clone());
        let id = match existing {
            Some(id) => id,
            None => match launcher::create(name, &[mod_id]).and_then(|id| Ok((id, launcher::playsets()?))) {
                Ok((id, list)) => { self.playsets = list; id }
                Err(e) => { self.msg = format!("Cannot create playset: {e}"); return; }
            },
        };
        if self.activate(&id) { self.start(); }
    }
    fn enter(&mut self, root: PathBuf) {
        if !root.is_dir() { self.msg = "Folder not found.".into(); return; }
        self.name = mod_name(&root);
        self.tabs.clear(); self.msg.clear();
        self.root = root; self.screen = Screen::Editor;
        self.reindex();
        self.map_on = true;
        self.goto = None;
        self.jumps.clear();
        self.inspector = Default::default();
        // Lists belong to the mod; only the chosen view carries over.
        self.browse.reset();
        self.entity = Default::default();
        self.newstate = Default::default();
        self.browse_stale = false;
        if let Some(game) = &self.finder.root {
            if !self.map.has(game, &self.root) { self.map = mapview::MapView::load(game.clone(), self.root.clone()); }
        }
        self.index_states();
        if let Some(game) = self.game_dir() { self.inspector.start(game, self.root.clone()); }
        // State ids in use, ready for New State.
        if let Some(game) = self.game_dir() { self.newstate.scan(&game, &self.root); }
    }
    fn open(&mut self, path: PathBuf) {
        self.map_on = false;
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) { self.cur = i; return; }
        match fs::read_to_string(&path) {
            Ok(s) => {
                // Text files are always UTF-8 with BOM. One without it opens as unsaved, so Ctrl+S adds it.
                let bom = !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
                let game = self.game_dir().is_some_and(|g| path.starts_with(g));
                let lacks = bom && !game && !s.starts_with(BOM);
                // Edited with plain newlines; Windows endings return on save.
                let crlf = s.contains("\r\n");
                let text = s.trim_start_matches(BOM).replace("\r\n", "\n");
                self.tabs.push(Tab { path, saved: if lacks { "\0".to_owned() } else { text.clone() }, text, bom, crlf, game });
                self.cur = self.tabs.len() - 1;
            }
            Err(e) => { self.msg = format!("Cannot open: {e}"); self.map_on = true; }
        }
    }
    fn save(&mut self) {
        let Some(t) = self.tabs.get_mut(self.cur) else { return };
        if t.game { return; }
        let (bom, path) = (t.bom, t.path.clone());
        match fs::write(&t.path, format!("{}{}", if bom { BOM } else { "" }, if t.crlf { t.text.replace('\n', "\r\n") } else { t.text.clone() })) {
            Ok(()) => { t.saved = t.text.clone(); self.msg.clear(); self.changed(&path); self.reindex(); }
            Err(e) => self.msg = format!("Save failed: {e}"),
        }
        self.name = mod_name(&self.root);
    }
    fn reindex(&mut self) {
        if let Some(g) = &self.finder.root { self.index.start(g.join("game"), self.root.clone()); }
    }
    fn create(&mut self) {
        let f = &self.form;
        if f.name.trim().is_empty() || f.id.trim().is_empty() { self.msg = "Name and ID are needed.".into(); return; }
        let parent = launcher::base().join("mod");
        let folder: String = f.name.chars().filter(|c| !"<>:\"/\\|?*".contains(*c) && !c.is_control()).collect();
        let folder = folder.trim().trim_end_matches('.');
        if folder.is_empty() { self.msg = "Name cannot be a folder name.".into(); return; }
        let root = parent.join(folder);
        let pick = |all: &str, on: &[bool]| all.split(',').zip(on).filter(|x| *x.1).map(|x| x.0.to_owned()).collect::<Vec<_>>();
        let data = serde_json::json!({
            "name": f.name.trim(), "id": f.id.trim(), "version": f.version.trim(), "supported_game_version": "1.15",
            "short_description": f.desc, "tags": pick(TAGS, &f.tags),
            "game_custom_data": { "multiplayer_synchronized": f.mp, "replace_paths": pick(PATHS, &f.paths) }
        });
        let made = (|| -> std::io::Result<()> {
            fs::create_dir_all(&parent)?;
            fs::create_dir(&root)?;
            for d in [".metadata", "common", "localization/english"] { fs::create_dir_all(root.join(d))?; }
            fs::write(root.join(".metadata/metadata.json"), format!("{data:#}\n"))
        })();
        match made { Ok(()) => { self.refresh(); self.enter(root) } Err(e) => self.msg = format!("Cannot create: {e}") }
    }
    fn tree(&mut self, ui: &mut egui::Ui, dir: &Path) {
        // In the game tree, the mod's folder of the same place tells which files have a copy.
        let twin = self.game_dir().and_then(|g| dir.strip_prefix(g).ok().map(|rel| index::list(ui, &self.root.join(rel))));
        for (p, is_dir) in index::list(ui, dir).iter() {
            let label = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if *is_dir {
                if label != ".git" { self.folder(ui, p, &label, false); }
            } else {
                let on = self.tabs.get(self.cur).is_some_and(|t| t.path == *p);
                let copied = twin.as_ref().is_some_and(|l| l.iter().any(|(m, d)| !d && m.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&label))));
                let r = ui.horizontal(|ui| {
                    let r = ui.selectable_label(on, label).hand();
                    if copied {
                        let (dot, hover) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, Color32::from_rgb(90, 220, 130));
                        hover.on_hover_text("Has a copy in the mod");
                    }
                    r
                }).inner;
                if r.double_clicked() { self.open(p.clone()); }
                r.context_menu(|ui| self.new_menu(ui, p));
            }
        }
    }
    fn folder(&mut self, ui: &mut egui::Ui, dir: &Path, label: &str, open: bool) {
        let r = egui::CollapsingHeader::new(label).id_salt(dir).default_open(open).show(ui, |ui| self.tree(ui, dir));
        r.header_response.on_hover_cursor(egui::CursorIcon::PointingHand).context_menu(|ui| self.new_menu(ui, dir));
    }
    fn new_menu(&mut self, ui: &mut egui::Ui, path: &Path) {
        let game = self.game_dir();
        match self.files.menu(ui, path, &self.root, game.as_deref(), &mut self.msg) {
            Some(files::Action::New(kind)) => {
                let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
                self.new_file = Some((dir.to_owned(), kind, String::new()));
            }
            Some(files::Action::Added(to)) => {
                self.changed(&to);
                self.reindex();
                // A file copied from the game opens ready to edit.
                let picture = to.extension().and_then(|e| e.to_str()).is_some_and(browse::is_picture);
                if to.is_file() && !picture && game.is_some_and(|g| path.starts_with(g)) { self.open(to); }
            }
            None => {}
        }
    }
    /// Opens the file of a listed definition and selects its name.
    fn open_entry(&mut self, path: PathBuf, section: browse::Section, nth: usize, id: &str) {
        self.open(path.clone());
        let Some(t) = self.tabs.get(self.cur).filter(|t| t.path == path) else { return };
        // Searched in the tab's text, so unsaved edits are counted.
        let found = browse::parse(section, &t.text);
        let hit = found.get(nth).filter(|f| f.id == id).or_else(|| found.iter().find(|f| f.id == id));
        if let Some(f) = hit {
            let (at, len) = (t.text[..f.at].chars().count(), t.text[f.at..f.at + f.len].chars().count());
            self.goto = Some((path, at, len));
        }
    }
    fn game_dir(&self) -> Option<PathBuf> { self.finder.root.as_ref().map(|r| r.join("game")) }
    /// Redraws the map if a change at `path` can alter it.
    fn changed(&mut self, path: &Path) {
        if path.starts_with(&self.root) { self.browse_stale = true; self.entity.stale = true; }
        if mapview::affects(&self.root, path) { self.map.refresh(); }
        if mapview::under(&self.root, path, &["map_data/state_regions"]) {
            if let Some(game) = self.game_dir() { self.newstate.scan(&game, &self.root); }
        }
        if jump::affects(&self.root, path) { self.index_states(); self.inspector.stale = true; }
        if mapview::under(&self.root, path, &["common/cultures", "common/religions"]) {
            if let Some(game) = self.game_dir() { self.inspector.start(game, self.root.clone()); }
        }
    }
    /// Writes an inspector edit into the mod. Open tabs follow; a tab with unsaved work blocks the edit.
    fn inspect_edit(&mut self, change: inspector::Change) {
        let Some(game) = self.game_dir() else { return };
        let done = (|| -> Result<Vec<pops::Write>, String> {
            // Read afresh, so positions match the files as they are now.
            let state = pops::load(&game, &self.root, &change.key)?;
            let writes = pops::plan(&state, &change.op, &game, &self.root, self.inspector.cultures())?;
            if let Some(t) = self.tabs.iter().find(|t| t.dirty() && writes.iter().any(|w| w.path == t.path)) {
                return Err(format!("Save or close {} first.", t.path.file_name().unwrap_or_default().to_string_lossy()));
            }
            for w in &writes {
                if let Some(folder) = w.path.parent() { fs::create_dir_all(folder).map_err(|e| e.to_string())?; }
                fs::write(&w.path, format!("{BOM}{}", w.text)).map_err(|e| format!("{}: {e}", w.path.display()))?;
            }
            Ok(writes)
        })();
        self.inspector.stale = true;
        match done {
            Ok(writes) => {
                self.written(&writes);
                if let pops::Op::Rename(name) = &change.op { self.map.rename(&change.key, name.trim()); }
            }
            Err(e) => self.msg = format!("Not saved: {e}"),
        }
    }
    /// Brings open tabs, the map and the lists up to date after files were written.
    fn written(&mut self, writes: &[pops::Write]) {
        self.msg.clear();
        for w in writes {
            for t in self.tabs.iter_mut().filter(|t| t.path == w.path) {
                t.crlf = w.text.contains("\r\n");
                t.text = w.text.replace("\r\n", "\n");
                t.saved = t.text.clone();
            }
            self.changed(&w.path);
        }
        self.reindex();
    }
    /// Writes map edits, all or none: an unsaved tab on any of the files stops the lot.
    fn put(&mut self, writes: &[pops::Write]) -> Result<(), String> {
        if writes.is_empty() { return Ok(()); }
        if let Some(t) = self.tabs.iter().find(|t| t.dirty() && writes.iter().any(|w| w.path == t.path)) {
            return Err(format!("Save or close {} first.", t.path.file_name().unwrap_or_default().to_string_lossy()));
        }
        for w in writes {
            if let Some(folder) = w.path.parent() { fs::create_dir_all(folder).map_err(|e| e.to_string())?; }
            fs::write(&w.path, format!("{BOM}{}", w.text)).map_err(|e| format!("{}: {e}", w.path.display()))?;
        }
        self.written(writes);
        self.inspector.stale = true;
        self.entity.stale = true;
        Ok(())
    }
    /// Creates a state, then moves its provinces in one at a time, owners kept.
    fn new_state(&mut self, request: newstate::Request) -> Result<String, String> {
        let game = self.game_dir().ok_or("Game folder not found.")?;
        // Several files follow one another, so no unsaved tab may be in the way of any of them.
        if self.tabs.iter().any(|t| t.dirty()) { return Err("Save or close unsaved files first.".into()); }
        let (writes, provinces) = newstate::plan(&game, &self.root, &request)?;
        // The new state joins the strategic region its first province came from.
        let region = provinces.first().and_then(|p| {
            let states = entity::docs(&game, &self.root, "map_data/state_regions");
            let old = states.iter().flat_map(|d| &d.nodes)
                .find(|n| entity::kid(n, "provinces").is_some_and(|l| l.kids.iter().any(|k| k.value.eq_ignore_ascii_case(p))))?;
            let regions = entity::docs(&game, &self.root, "common/strategic_regions");
            let found = regions.iter().flat_map(|d| &d.nodes)
                .filter(|n| entity::kid(n, "states").is_some_and(|l| l.kids.iter().any(|k| k.value == entity::bare(&old.key)))).last()?;
            let list = entity::kid(found, "states")?.kids.iter().map(|k| k.value.clone()).collect::<Vec<_>>();
            Some((entity::bare(&found.key).to_owned(), list))
        });
        self.put(&writes)?;
        for p in &provinces {
            let (writes, _) = transfer::province(&game, &self.root, p, &request.key)?;
            self.put(&writes)?;
        }
        if let Some((name, mut states)) = region {
            states.push(request.key.clone());
            let writes = entity::plan(&game, &self.root, &entity::Target::Region(name), &entity::Edit::States(states))?;
            self.put(&writes)?;
        }
        // Left selected, so Ctrl + click can add provinces straight away.
        let _ = self.entity.close();
        let _ = self.inspector.select(request.key.clone(), vec![], None);
        Ok(if provinces.is_empty() {
            format!("{} created. Ctrl + click provinces to add them, then give it a strategic region.", request.key)
        } else {
            format!("{} created with {} provinces.", request.key, provinces.len())
        })
    }
    /// Ctrl + click on the map: with a country open, give it the state; with a state open, move the province into it.
    /// Alt + click with a country open gives it that province alone.
    fn transfer(&mut self, province: String, state: Option<String>, alone: bool) {
        let Some(game) = self.game_dir() else { return };
        let done = if let Some(entity::Target::Country(tag, _)) = self.entity.target() {
            match &state {
                Some(s) if alone => transfer::split(&game, &self.root, s, &province, tag),
                Some(s) => transfer::owner(&game, &self.root, s, &province, tag),
                None => Err("This province belongs to no state.".to_owned()),
            }
        } else if alone {
            Err("Alt + click needs a country selected.".to_owned())
        } else if let Some(key) = self.inspector.selected() {
            transfer::province(&game, &self.root, &province, key)
        } else {
            Err("Select a country or a state first.".to_owned())
        };
        let done = done.and_then(|(writes, note)| { self.put(&writes)?; Ok(note) });
        match done {
            Ok(note) => self.msg = note,
            Err(e) => self.msg = format!("Not changed: {e}"),
        }
    }
    /// Carries out what the country or region panel asked for.
    fn entity_action(&mut self, action: entity::Action) {
        let (target, edit) = match action {
            entity::Action::Edit(target, edit) => (target, edit),
            entity::Action::OpenRegion(path, key) => {
                self.open(path.clone());
                let Some(t) = self.tabs.get(self.cur).filter(|t| t.path == path) else { return };
                if let Some(n) = entity::parse(&t.text).iter().find(|n| entity::bare(&n.key) == key) {
                    let (at, len) = (t.text[..n.start].chars().count(), n.key.chars().count());
                    self.goto = Some((path, at, len));
                }
                return;
            }
        };
        let Some(game) = self.game_dir() else { return };
        let done = (|| -> Result<Vec<pops::Write>, String> {
            let writes = entity::plan(&game, &self.root, &target, &edit)?;
            if let Some(t) = self.tabs.iter().find(|t| t.dirty() && writes.iter().any(|w| w.path == t.path)) {
                return Err(format!("Save or close {} first.", t.path.file_name().unwrap_or_default().to_string_lossy()));
            }
            for w in &writes {
                if let Some(folder) = w.path.parent() { fs::create_dir_all(folder).map_err(|e| e.to_string())?; }
                fs::write(&w.path, format!("{BOM}{}", w.text)).map_err(|e| format!("{}: {e}", w.path.display()))?;
            }
            Ok(writes)
        })();
        self.entity.stale = true;
        match done {
            Ok(writes) => self.written(&writes),
            Err(e) => self.msg = format!("Not saved: {e}"),
        }
    }
    /// Notes where every state's data lives, for the map's Go to menu.
    fn index_states(&mut self) {
        if let Some(game) = self.game_dir() { self.jumps.start(game, self.root.clone()); }
    }
    /// Opens the file holding a state's entry and selects it there.
    fn go_to(&mut self, kind: jump::Kind, key: &str) {
        let Some(path) = self.jumps.get(kind, key).map(Path::to_owned) else {
            self.msg = if self.jumps.busy() { "Still indexing. Try again in a moment.".into() } else { format!("No {} entry found for {key}.", kind.label()) };
            return;
        };
        self.msg.clear();
        self.open(path.clone());
        // The tab's text, so unsaved edits are counted.
        let Some(t) = self.tabs.get(self.cur).filter(|t| t.path == path) else { return };
        match jump::locate(kind, &t.text, key) {
            Some((at, len)) => self.goto = Some((path, at, len)),
            None => self.msg = format!("{key} is no longer in this file."),
        }
    }
    /// True if the current file belongs to the base game and so cannot be edited.
    fn locked(&self) -> bool { self.tabs.get(self.cur).is_some_and(|t| t.game) }
    /// Keeps open tabs in step with a rename or delete.
    fn file_dialogs(&mut self, ctx: &egui::Context) {
        let Some(change) = self.files.dialogs(ctx, &mut self.msg) else { return };
        self.changed(&change.from);
        if let Some(to) = &change.to { self.changed(to); }
        match &change.to {
            Some(to) => for t in &mut self.tabs {
                if let Ok(rest) = t.path.strip_prefix(&change.from) {
                    t.path = if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) };
                }
            },
            None => self.tabs.retain(|t| !t.path.starts_with(&change.from)),
        }
        self.cur = self.cur.min(self.tabs.len().saturating_sub(1));
        self.discard = None;
        self.reindex();
    }
    fn new_dialog(&mut self, ctx: &egui::Context) {
        let Some((dir, ext, mut name)) = self.new_file.take() else { return };
        let (mut ok, mut cancel) = (false, false);
        egui::Modal::new("new".into()).show(ctx, |ui| {
            ui.label(if ext == "folder" { "New folder name".to_owned() } else { format!("New .{ext} file name") });
            let r = ui.text_edit_singleline(&mut name);
            ok = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !ok { r.request_focus(); }
            ui.horizontal(|ui| { ok |= ui.button("Create").hand().clicked(); cancel = ui.button("Cancel").hand().clicked(); });
        });
        if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) { return; }
        let n = name.trim();
        if ok && !n.is_empty() {
            if n.contains(|c| "<>:\"/\\|?*".contains(c)) { self.msg = "Name has a character files cannot use.".into(); }
            else if ext == "folder" {
                match fs::create_dir(dir.join(n)) {
                    Ok(()) => return,
                    Err(e) => self.msg = format!("Cannot create folder: {e}"),
                }
            }
            else {
                let mut file = n.to_owned();
                if !file.to_lowercase().ends_with(&format!(".{ext}")) { file = format!("{file}.{ext}"); }
                let path = dir.join(file);
                let body = if ext == "yml" { "\u{feff}l_english:\n" } else { "\u{feff}" };
                match fs::OpenOptions::new().write(true).create_new(true).open(&path)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, body.as_bytes())) {
                    Ok(()) => { self.changed(&path); self.open(path); return; }
                    Err(e) => self.msg = format!("Cannot create: {e}"),
                }
            }
        }
        self.new_file = Some((dir, ext, name));
    }
    fn hub(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("side").resizable(false).exact_width(230.0)
            .frame(egui::Frame::new().fill(theme::SURFACE).inner_margin(22.0)).show(ctx, |ui| {
                ui.label(RichText::new("Victoria's").size(32.0).strong());
                ui.label(RichText::new("Secret").size(32.0).color(theme::ACCENT).strong());
                ui.label(RichText::new("by Yan.is.suffering").color(theme::MUTED));
            });
        let page = egui::Frame::new().fill(theme::BG).inner_margin(24.0);
        egui::CentralPanel::default().frame(page).show(ctx, |ui| {
            theme::flat(ui);
            ui.horizontal_wrapped(|ui| {
                let active = self.playsets.iter().find(|p| Some(&p.id) == self.chosen.as_ref()).map_or("No playset".into(), |p| p.name.clone());
                let mut pick = None;
                egui::ComboBox::from_id_salt("playset").width(220.0).selected_text(active).show_ui(ui, |ui| {
                    for p in &self.playsets {
                        if ui.selectable_label(Some(&p.id) == self.chosen.as_ref(), &p.name).hand().clicked() { pick = Some(p.id.clone()); }
                    }
                }).response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if let Some(id) = pick { if self.activate(&id) { self.chosen = Some(id); } }
                if ui.button("Create Playset").hand().clicked() { self.picker = Some((String::new(), vec![])); }
                if theme::main_button(ui, "Launch Game") { self.play(); }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Create Mod").hand().clicked() { self.form = Form::default(); self.msg.clear(); self.screen = Screen::Create; }
                if ui.button("Open Existing Mod").hand().clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_directory(launcher::base().join("mod")).pick_folder() { self.enter(p); }
                }
                if ui.button("Refresh").hand().clicked() { self.msg.clear(); self.refresh(); }
            });
            if self.mods.is_empty() { ui.label(format!("No mods in {}", launcher::base().join("mod").display())); }
            let mut open = None;
            let mut run = None;
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for m in &self.mods {
                // The whole card opens the mod. The play button sits on top and takes its own clicks.
                let card = egui::UiBuilder::new().id_salt(&m.path).sense(egui::Sense::click());
                let response = ui.scope_builder(card, |ui| {
                    let fill = if ui.response().hovered() { theme::HOVER } else { theme::CARD };
                    egui::Frame::new().fill(fill).corner_radius(14).inner_margin(14.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.style_mut().interaction.selectable_labels = false;
                        ui.horizontal(|ui| {
                            theme::monogram(ui, &m.name);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&m.name).strong());
                                ui.label(RichText::new(m.path.display().to_string()).small().color(theme::MUTED));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::play_button(ui) { run = Some((m.path.clone(), m.name.clone())); }
                            });
                        });
                    });
                }).response;
                if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { open = Some(m.path.clone()); }
            });
            if let Some((path, name)) = run { self.launch_only(&path, &name); }
            if let Some(p) = open { self.enter(p); }
        });
        self.playset_window(ctx);
    }
    fn playset_window(&mut self, ctx: &egui::Context) {
        let Some((mut name, mut chosen)) = self.picker.take() else { return };
        let (mut ok, mut cancel) = (false, false);
        egui::Modal::new("playset_new".into()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("Create Playset");
            ui.label("Name");
            ui.text_edit_singleline(&mut name);
            ui.label("Mods (number is load order, follows tick order)");
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| for m in &self.mods {
                if m.id.is_empty() { continue; }
                let at = chosen.iter().position(|id| *id == m.id);
                let mut on = at.is_some();
                let label = match at { Some(i) => format!("{}. {}", i + 1, m.name), None => m.name.clone() };
                if ui.checkbox(&mut on, label).on_hover_cursor(egui::CursorIcon::PointingHand).changed() {
                    if on { chosen.push(m.id.clone()); } else { chosen.retain(|id| *id != m.id); }
                }
            });
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!name.trim().is_empty(), |ui| ok = theme::main_button(ui, "Create"));
                cancel = ui.button("Cancel").hand().clicked();
            });
        });
        if cancel { return; }
        if ok {
            match launcher::create(name.trim(), &chosen).and_then(|id| Ok((id, launcher::playsets()?))) {
                Ok((id, list)) => { self.playsets = list; if self.activate(&id) { self.chosen = Some(id); } return; }
                Err(e) => self.msg = format!("Cannot create playset: {e}"),
            }
        }
        self.picker = Some((name, chosen));
    }
    fn create_screen(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Create Mod");
            let f = &mut self.form;
            for (label, value) in [("Name", &mut f.name), ("ID", &mut f.id), ("Version", &mut f.version), ("Short description", &mut f.desc)] {
                ui.label(label);
                ui.add(egui::TextEdit::singleline(value).desired_width(520.0));
            }
            ui.label("Supported game version: 1.15");
            ui.checkbox(&mut f.mp, "Multiplayer synchronized").on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.separator(); ui.label("Tags");
            ui.horizontal_wrapped(|ui| for (t, on) in TAGS.split(',').zip(&mut f.tags) { ui.toggle_value(on, t).hand(); });
            ui.separator(); ui.label("Replace paths");
            if ui.button("Complete Overhaul").hand().clicked() { let all = f.paths.iter().all(|x| *x); f.paths.fill(!all); }
            ui.horizontal_wrapped(|ui| for (t, on) in PATHS.split(',').zip(&mut f.paths) { ui.toggle_value(on, t).hand(); });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Create").hand().clicked() { self.create(); }
                if ui.button("Cancel").hand().clicked() { self.screen = Screen::Hub; self.msg.clear(); }
            });
        });
    }
    /// True when a text file is on screen. `map_on` only says which side was used last.
    fn files_shown(&self) -> bool { !self.tabs.is_empty() && (self.dock.map_side.is_some() || !self.map_on) }
    fn editor(&mut self, ctx: &egui::Context) {
        if self.tabs.is_empty() { self.map_on = true; }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) && self.files_shown() { self.save(); }
        let bar = egui::Frame::new().fill(theme::SURFACE).inner_margin(8.0);
        egui::TopBottomPanel::top("bar").frame(bar).show(ctx, |ui| ui.horizontal(|ui| {
            theme::flat(ui);
            ui.heading("Secret Editor");
            ui.add_space(16.0);
            if self.files_shown() && !self.locked() && ui.button("Save").hand().clicked() { self.save(); }
            if ui.button("Exit to Hub").hand().clicked() {
                if self.tabs.iter().any(Tab::dirty) { self.msg = "Unsaved changes. Save or close tabs first.".into(); }
                else { self.msg.clear(); self.refresh(); }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Launch Game").hand().clicked() { self.play(); }
                if ui.button("Launch Mod").hand().clicked() { self.launch_mod(); }
            });
        }));
        let rail = egui::Frame::new().fill(theme::SURFACE).inner_margin(4.0);
        egui::SidePanel::left("rail").resizable(false).exact_width(48.0).frame(rail).show(ctx, |ui| browse::rail(ui, &mut self.browse.view));
        egui::SidePanel::left("tree").default_width(270.0).frame(egui::Frame::new().fill(theme::SURFACE).inner_margin(10.0)).show(ctx, |ui| {
            let (root, name, game) = (self.root.clone(), self.name.clone(), self.game_dir());
            if self.browse.view == browse::View::Directory {
                let hidden = egui::scroll_area::ScrollBarVisibility::AlwaysHidden;
                egui::ScrollArea::both().auto_shrink(false).scroll_bar_visibility(hidden).show(ui, |ui| {
                    theme::flat(ui);
                    self.folder(ui, &root, &name, true);
                    if let Some(game) = &game {
                        ui.separator();
                        self.folder(ui, game, "game", false);
                    }
                });
                return;
            }
            // Taken out while drawing, so that its right click menus can use the app.
            let mut browse = std::mem::take(&mut self.browse);
            if std::mem::take(&mut self.browse_stale) { browse.stale(); }
            let chosen = browse.show(ui, &root, game.as_deref(), &mut |ui, p| self.new_menu(ui, p))
                .map(|e| (e.path.clone(), e.section, e.nth, e.id.clone()));
            self.browse = browse;
            if let Some((path, section, nth, id)) = chosen { self.open_entry(path, section, nth, &id); }
        });
        // The inspector sits beside the map, so it hides while only files are showing.
        if self.map_on || self.dock.map_side.is_some() {
            if self.inspector.stale { if let Some(game) = self.game_dir() { self.inspector.reload(&game, &self.root); } }
            for change in self.inspector.show(ctx) { self.inspect_edit(change); }
            if let Some(game) = self.game_dir() { self.entity.poll(ctx, &game, &self.root); }
            for action in self.entity.show(ctx, &self.inspector) { self.entity_action(action); }
        }
        let log = egui::Frame::new().fill(theme::SURFACE).inner_margin(8.0);
        if let Some(t) = self.tabs.get(self.cur).filter(|t| !t.game) { self.lint.update(&t.path, &t.text, t.bom, &self.index); }
        let shown = self.files_shown();
        let file = self.tabs.get(self.cur).filter(|t| shown && !t.game).map(|t| t.path.as_path());
        self.output.show(ctx, log, &self.root, !shown, self.lint.problems(file));
        self.index.poll(ctx);
        self.jumps.poll(ctx);
        self.newstate.poll(ctx);
        if let Some(request) = self.newstate.show(ctx) {
            match self.new_state(request) {
                Ok(note) => { self.newstate.close(); self.msg = note; }
                Err(e) => self.newstate.fail(e),
            }
        }
        self.inspector.poll(ctx);
        if shown { self.find.keys(ctx, !self.map_on); }
        let page = egui::Frame::new().fill(theme::BG);
        egui::CentralPanel::default().frame(page).show(ctx, |ui| self.panes(ui));
    }
    /// The map and the files, sharing one tab strip or each in its own pane.
    fn panes(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let split = self.dock.split(area).filter(|_| !self.tabs.is_empty());
        let mut strips = vec![];
        match split {
            Some((map, files)) => {
                // A click in a pane makes it the one in use.
                if let Some(p) = ui.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_pressed())) {
                    if map.contains(p) { self.map_on = true; } else if files.contains(p) { self.map_on = false; }
                }
                strips.push(self.pane(ui, map, "map_pane", true, false));
                strips.push(self.pane(ui, files, "files_pane", false, true));
                self.dock.divider(ui, area);
            }
            None => strips.push(self.pane(ui, area, "one_pane", true, true)),
        }
        if !self.tabs.is_empty() { self.dock.drop_tab(ui.ctx(), area, &strips); }
    }
    /// One pane: a tab strip holding the given groups, then the page. Returns the strip's area.
    fn pane(&mut self, ui: &mut egui::Ui, rect: egui::Rect, salt: &str, map: bool, files: bool) -> egui::Rect {
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(rect));
        pane.set_clip_rect(rect.intersect(ui.clip_rect()));
        let strip = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), dock::STRIP));
        pane.painter().rect_filled(strip, 0.0, theme::SURFACE);
        let mut bar = pane.new_child(egui::UiBuilder::new().id_salt("strip").max_rect(egui::Rect::from_min_max(strip.min + egui::vec2(6.0, 4.0), strip.max - egui::vec2(6.0, 0.0))));
        bar.set_clip_rect(strip.intersect(pane.clip_rect()));
        egui::ScrollArea::horizontal().id_salt("tab_scroll").scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR | egui::scroll_area::ScrollSource::MOUSE_WHEEL).show(&mut bar, |ui| ui.horizontal_top(|ui| {
            theme::flat(ui);
            ui.spacing_mut().item_spacing.x = 2.0;
            if map { self.map_tab(ui, !files || self.map_on || self.tabs.is_empty()); }
            if files { self.file_tabs(ui, map); }
        }));
        let body = egui::Rect::from_min_max(egui::pos2(rect.left(), strip.bottom()), rect.max).shrink(8.0);
        let mut page = pane.new_child(egui::UiBuilder::new().id_salt("page").max_rect(body));
        page.set_clip_rect(body.expand(4.0).intersect(pane.clip_rect()));
        // With one shared strip, the tab in use decides the page.
        if map && (!files || self.map_on || self.tabs.is_empty()) {
            match self.map.show(&mut page, self.map_on) {
                Some(mapview::Request::Reload) => { self.map.refresh(); self.index_states(); }
                Some(mapview::Request::Go(kind, key)) => { self.go_to(kind, &key); page.ctx().request_repaint(); }
                Some(mapview::Request::Transfer { province, state, alone }) => { self.transfer(province, state, alone); page.ctx().request_repaint(); }
                Some(mapview::Request::NewState) => { self.newstate.open(); page.ctx().request_repaint(); }
                Some(mapview::Request::Select(target)) => {
                    // Only one of the two panels is open at a time.
                    let (change, action) = match target {
                        Some(entity::Target::State(k, clicked)) => {
                            let action = self.entity.close();
                            let owners = self.map.owners(&k);
                            (self.inspector.select(k, owners, clicked), action)
                        }
                        Some(other) => (self.inspector.close(), self.entity.select(other)),
                        None => (self.inspector.close(), self.entity.close()),
                    };
                    if let Some(c) = change { self.inspect_edit(c); }
                    if let Some(a) = action { self.entity_action(a); }
                    page.ctx().request_repaint();
                }
                None => {}
            }
        } else { self.code(&mut page); }
        strip
    }
    fn map_tab(&mut self, ui: &mut egui::Ui, active: bool) {
        let label = RichText::new("Map");
        let label = if active { label.strong().color(theme::ACCENT) } else { label.weak() };
        // Same frame and row as file tabs, so both sit on one line.
        egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| ui.horizontal_top(|ui| {
            let r = ui.add(egui::Button::new(label).sense(egui::Sense::click_and_drag())).hand();
            if r.clicked() { self.map_on = true; }
            if r.drag_started() { self.dock.drag(dock::Group::Map); }
        }));
    }
    fn file_tabs(&mut self, ui: &mut egui::Ui, shared: bool) {
        let (mut close, mut others) = (None, false);
        for (i, t) in self.tabs.iter().enumerate() {
            let n = t.path.file_name().unwrap_or_default().to_string_lossy();
            let active = i == self.cur && !(shared && self.map_on);
            // Name and close button share one surface; the active one merges with the page.
            let fill = if active { theme::BG } else { Color32::TRANSPARENT };
            egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| ui.horizontal_top(|ui| {
                let label = RichText::new(format!("{}{n}{}", if t.dirty() { "● " } else { "" }, if t.game { " (game)" } else { "" }));
                let label = if active { label.strong() } else { label.weak() };
                let r = ui.add(egui::Button::new(label).sense(egui::Sense::click_and_drag())).hand();
                if r.clicked() { self.cur = i; self.map_on = false; }
                if r.drag_started() { self.dock.drag(dock::Group::Files); }
                let ask = self.discard == Some(i);
                if ui.button(if ask { "Discard?" } else { "×" }).hand().on_hover_text("Alt + click closes all other files").clicked() {
                    if ui.input(|i| i.modifiers.alt) { others = true; }
                    else if t.dirty() && !ask { self.discard = Some(i); } else { close = Some(i); }
                }
            }));
        }
        if others { self.close_others(); ui.ctx().request_repaint(); }
        if let Some(i) = close {
            self.tabs.remove(i); self.discard = None;
            if self.cur > i || self.cur >= self.tabs.len() { self.cur = self.cur.saturating_sub(1); }
            if self.tabs.is_empty() { self.map_on = true; }
            ui.ctx().request_repaint();
        }
    }
    /// Closes every file but the current one. Unsaved files stay, so nothing is lost.
    fn close_others(&mut self) {
        let Some(current) = self.tabs.get(self.cur).map(|t| t.path.clone()) else { return };
        self.tabs.retain(|t| t.path == current || t.dirty());
        self.cur = self.tabs.iter().position(|t| t.path == current).unwrap_or(0);
        self.discard = None;
        if self.tabs.len() > 1 { self.msg = "Unsaved files were kept open.".into(); }
    }
    /// The text editor of the current file.
    fn code(&mut self, ui: &mut egui::Ui) {
        let Some(t) = self.tabs.get_mut(self.cur) else { return };
        let find = &mut self.find;
        let locked = t.game;
        if locked { ui.label(RichText::new("Base game file, read only. Use Copy to mod to edit.").color(theme::MUTED)); }
        find.bar(ui, &mut t.text, &self.root, locked);
        let id = egui::Id::new(("code", &t.path));
        let multi = &mut self.multi;
        let (mut moved, mut indented) = (false, None);
        if locked { multi.clear(); } else {
            self.complete.before(ui, id);
            moved = multi.before(ui, id, &mut t.text);
            indented = indent_on_enter(ui, id, &mut t.text);
        }
        egui::ScrollArea::both().id_salt(&t.path).auto_shrink(false).show(ui, |ui| { ui.horizontal_top(|ui| {
            let (gutter, _) = ui.allocate_exact_size(egui::vec2(52.0, 0.0), egui::Sense::hover());
            let dark = ui.visuals().dark_mode;
            let mut layout = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _: f32| {
                let job = ui.memory_mut(|m| m.caches.cache::<egui::cache::FrameCache<LayoutJob, Highlighter>>().get((buf.as_str(), dark)));
                ui.fonts(|f| f.layout_job(job))
            };
            // A `&str` buffer can be selected and copied but not changed.
            let mut view = t.text.as_str();
            let buffer: &mut dyn egui::TextBuffer = if locked { &mut view } else { &mut t.text };
            let out = egui::TextEdit::multiline(buffer).id(id).code_editor().frame(false).desired_width(f32::INFINITY).layouter(&mut layout).show(ui);
            let color = ui.visuals().weak_text_color();
            for (i, row) in out.galley.rows.iter().enumerate() {
                // Only numbers that are on screen.
                let y = out.galley_pos.y + row.pos.y;
                if y < ui.clip_rect().top() - 30.0 || y > ui.clip_rect().bottom() { continue; }
                let pos = egui::pos2(gutter.right() - 6.0, out.galley_pos.y + row.pos.y);
                ui.painter().text(pos, egui::Align2::RIGHT_TOP, i + 1, FontId::new(17.0, FontFamily::Monospace), color);
            }
            if !locked {
                self.complete.after(ui, &out, &mut t.text, &t.path, self.lint.schema(), &self.index);
                self.lint.update(&t.path, &t.text, t.bom, &self.index);
                squiggle::paint(ui, self.lint.problems(Some(&t.path)), &t.text, &out.galley, out.galley_pos);
            }
            find.paint(ui, &t.text, &out.galley, out.galley_pos);
            multi.paint(ui, &out.galley, out.galley_pos);
            // A jump from the map: select the entry and bring it to the middle.
            if self.goto.as_ref().is_some_and(|g| g.0 == t.path) {
                if let Some((_, at, len)) = self.goto.take() {
                    use egui::text::{CCursor, CCursorRange};
                    let mut state = out.state.clone();
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(at), CCursor::new(at + len))));
                    state.store(ui.ctx(), id);
                    ui.memory_mut(|m| m.request_focus(id));
                    let cursor = out.galley.pos_from_cursor(CCursor::new(at));
                    ui.scroll_to_rect(cursor.translate(out.galley_pos.to_vec2()), Some(egui::Align::Center));
                    ui.ctx().request_repaint();
                }
            }
            if moved { ui.ctx().request_repaint(); }
            if let Some(at) = indented {
                let cursor = out.galley.pos_from_cursor(egui::text::CCursor::new(at));
                ui.scroll_to_rect(cursor.translate(out.galley_pos.to_vec2()), None);
            }
        });
        // Room to scroll 20 lines past the end.
        let line = ui.fonts(|f| f.row_height(&FontId::new(17.0, FontFamily::Monospace)));
        ui.add_space(line * 20.0);
        });
        if std::mem::take(&mut self.find.wanted) {
            let open: Vec<(&Path, &str)> = self.tabs.iter().map(|t| (t.path.as_path(), t.text.as_str())).collect();
            self.find.search_all(&self.root, &open);
        }
        if let Some((path, ordinal)) = self.find.go.take() {
            self.open(path);
            self.find.jump_to(ordinal);
        }
    }
}

/// Enter keeps the line's indentation; a blank line starts the next one at column zero.
/// Returns the new cursor position when it handled the key.
fn indent_on_enter(ui: &egui::Ui, id: egui::Id, text: &mut String) -> Option<usize> {
    if !ui.memory(|m| m.has_focus(id)) { return None; }
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id)?;
    let range = state.cursor.char_range()?;
    if !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) { return None; }
    let (a, b) = (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index));
    let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |c| c.0);
    let (start, end) = (byte(a), byte(b));
    let line = text[..start].rsplit('\n').next().unwrap_or("");
    let indent: String = if line.trim().is_empty() { String::new() } else { line.chars().take_while(|c| *c == ' ' || *c == '\t').collect() };
    let insert = format!("\n{indent}");
    text.replace_range(start..end, &insert);
    let at = a + insert.chars().count();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
    state.store(ui.ctx(), id);
    Some(at)
}

/// Colors: comments grey, strings green, braces and numbers rose, keys violet.
#[derive(Default)]
struct Highlighter;
impl egui::cache::ComputerMut<(&str, bool), LayoutJob> for Highlighter {
    fn compute(&mut self, (src, dark): (&str, bool)) -> LayoutJob { highlight(src, dark) }
}
fn highlight(src: &str, dark: bool) -> LayoutJob {
    let plain = if dark { Color32::from_rgb(242, 240, 248) } else { Color32::from_rgb(17, 27, 48) };
    let grey = Color32::from_gray(if dark { 160 } else { 95 });
    let green = if dark { Color32::from_rgb(140, 230, 190) } else { Color32::from_rgb(31, 92, 69) };
    let red = if dark { Color32::from_rgb(255, 140, 175) } else { Color32::from_rgb(133, 32, 44) };
    let gold = if dark { Color32::from_rgb(185, 165, 255) } else { Color32::from_rgb(107, 77, 0) };
    let font = FontId::new(17.0, FontFamily::Monospace);
    let mut job = LayoutJob::default();
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        let word = |c: char| c.is_alphanumeric() || "_.:-".contains(c);
        let (len, color) = match c {
            '#' => (rest.find('\n').unwrap_or(rest.len()), grey),
            '"' => (rest[1..].find(['"', '\n']).map_or(rest.len(), |i| i + 2), green),
            '{' | '}' => (1, red),
            c if word(c) => {
                let n = rest.find(|c| !word(c)).unwrap_or(rest.len());
                let key = rest[n..].trim_start_matches(' ').starts_with(['=', '<', '>']) || rest[..n].ends_with(':');
                (n, if key { gold } else if c.is_ascii_digit() { red } else { plain })
            }
            c => (c.len_utf8(), plain),
        };
        // Neighbours of one colour share a section; far fewer to lay out.
        match job.sections.last_mut() {
            Some(s) if s.format.color == color => { job.text.push_str(&rest[..len]); s.byte_range.end = job.text.len(); }
            _ => job.append(&rest[..len], 0.0, egui::TextFormat::simple(font.clone(), color)),
        }
        rest = &rest[len..];
    }
    job
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && self.tabs.iter().any(Tab::dirty) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.msg = "Unsaved changes. Save or close tabs first.".into();
        }
        if !self.msg.is_empty() {
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| { ui.label(&self.msg); });
        }
        match self.screen {
            Screen::Editor => { self.editor(ctx); self.new_dialog(ctx); self.file_dialogs(ctx); }
            Screen::Hub => self.hub(ctx),
            Screen::Create => { egui::CentralPanel::default().show(ctx, |ui| self.create_screen(ui)); }
        }
        self.finder.show(ctx);
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1200.0, 780.0]), ..Default::default() };
    eframe::run_native("Victoria's Secret", options, Box::new(|cc| {
        let mut fonts = egui::FontDefinitions::default();
        for (name, data, family) in [("ui", &include_bytes!("../assets/ui.ttf")[..], FontFamily::Proportional), ("mono", &include_bytes!("../assets/mono.ttf")[..], FontFamily::Monospace)] {
            fonts.font_data.insert(name.into(), egui::FontData::from_static(data).into());
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
        cc.egui_ctx.set_fonts(fonts);
        theme::apply(&cc.egui_ctx);
        Ok(Box::new(App::new()))
    }))
}

#[cfg(test)]
mod split_tests {
    use super::*;
    use dock::Side;
    use egui::{pos2, Event, Pos2, Rect};

    /// Drags tabs about in the real editor screen, without a window.
    #[test]
    fn tabs_drag_into_panes_and_back() {
        let root = std::env::temp_dir().join("se_split_test");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "\u{feff}x = y\n").unwrap();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut app = App::new();
        app.screen = Screen::Editor;
        app.root = root.clone();
        app.open(root.join("a.txt"));
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0));
        let frame = |app: &mut App, events: Vec<Event>| {
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| app.editor(ctx));
        };
        for _ in 0..5 { frame(&mut app, vec![]); }
        let panel = |name: &str| egui::containers::panel::PanelState::load(&ctx, egui::Id::new(name)).unwrap().rect;
        let area = Rect::from_min_max(pos2(panel("tree").right(), panel("bar").bottom()), pos2(1400.0, panel("output").top()));
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let drag = |app: &mut App, from: Pos2, to: Pos2| {
            frame(app, vec![Event::PointerMoved(from)]);
            frame(app, vec![button(from, true)]);
            frame(app, vec![Event::PointerMoved(from + egui::vec2(20.0, 20.0))]);
            frame(app, vec![Event::PointerMoved(to)]);
            frame(app, vec![button(to, false)]);
            for _ in 0..3 { frame(app, vec![]); }
        };
        let tab = area.min + egui::vec2(30.0, 24.0);
        // The log panel may move when the layout changes, so stay clear of the bottom.
        drag(&mut app, tab, pos2(area.right() - 40.0, area.center().y));
        assert_eq!(app.dock.map_side, Some(Side::Right));
        assert!(app.files_shown());

        // Each side takes its own clicks.
        let (map, files) = app.dock.split(area).unwrap();
        assert!(map.left() > files.right());
        for (at, map_used) in [(map.center(), true), (files.center(), false)] {
            frame(&mut app, vec![Event::PointerMoved(at)]);
            frame(&mut app, vec![button(at, true)]);
            frame(&mut app, vec![button(at, false)]);
            assert_eq!(app.map_on, map_used);
            assert!(app.files_shown());
        }

        // Map tab, now in the right pane, to the left edge.
        drag(&mut app, map.min + egui::vec2(30.0, 24.0), pos2(area.left() + 40.0, area.center().y));
        assert_eq!(app.dock.map_side, Some(Side::Left));

        // File tab onto the map's tab strip: one strip again.
        let (map, files) = app.dock.split(area).unwrap();
        drag(&mut app, files.min + egui::vec2(40.0, 24.0), map.min + egui::vec2(200.0, 20.0));
        assert_eq!(app.dock.map_side, None);

        // File tab downwards puts the files under the map.
        drag(&mut app, area.min + egui::vec2(130.0, 24.0), pos2(area.center().x, area.bottom() - 30.0));
        assert_eq!(app.dock.map_side, Some(Side::Top));

        // Closing the last file leaves the map filling the space.
        app.tabs.clear();
        for _ in 0..3 { frame(&mut app, vec![]); }
        assert!(app.map_on && !app.files_shown());
    }
}

#[cfg(test)]
mod game_file_tests {
    use super::*;
    use egui::{Event, Key, Modifiers};

    #[test]
    fn base_game_files_cannot_be_changed() {
        let root = std::env::temp_dir().join("se_locked_test");
        let file = root.join("game/common/a.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "x = y\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new();
        app.screen = Screen::Editor;
        app.finder.root = Some(root.clone());
        app.root = root.join("mod");
        app.open(file.clone());
        assert!(app.locked() && !app.tabs[0].dirty());
        let frame = |app: &mut App, events: Vec<Event>| { let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| app.editor(ctx)); };
        frame(&mut app, vec![]);
        ctx.memory_mut(|m| m.request_focus(egui::Id::new(("code", &file))));
        for e in [Event::Text("z".into()), Event::Paste("z".into())] { frame(&mut app, vec![e]); }
        for key in [Key::Enter, Key::Backspace, Key::Delete] { frame(&mut app, vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]); }
        app.save();
        assert_eq!(app.tabs[0].text, "x = y\n");
        assert_eq!(fs::read_to_string(&file).unwrap(), "x = y\n");
    }
}

#[cfg(test)]
mod goto_tests {
    use super::*;

    #[test]
    fn jumps_to_a_states_entry() {
        let root = std::env::temp_dir().join("se_goto_test");
        let file = root.join("game/common/history/pops/a.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("POPS = {{\n{}s:STATE_X = {{ }}\n}}\n", "\n".repeat(200))).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new();
        app.screen = Screen::Editor;
        app.finder.root = Some(root.clone());
        app.root = root.join("mod");
        app.index_states();
        let frame = |app: &mut App| { let _ = ctx.run(Default::default(), |ctx| app.editor(ctx)); };
        for _ in 0..200 { frame(&mut app); if !app.jumps.busy() { break; } std::thread::sleep(std::time::Duration::from_millis(10)); }
        app.go_to(jump::Kind::Pops, "STATE_X");
        for _ in 0..5 { frame(&mut app); }
        let id = egui::Id::new(("code", &file));
        let range = egui::text_edit::TextEditState::load(&ctx, id).unwrap().cursor.char_range().unwrap();
        let (a, b) = (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index));
        assert_eq!(app.tabs[0].text.chars().skip(a).take(b - a).collect::<String>(), "s:STATE_X");
        assert!(app.goto.is_none() && !app.map_on);
    }
}

#[cfg(test)]
mod inspector_tests {
    use super::*;

    #[test]
    fn inspector_draws_and_saves_into_the_mod() {
        let root = std::env::temp_dir().join("se_inspect_test");
        let _ = fs::remove_dir_all(&root);
        let file = root.join("game/common/history/pops/a.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "POPS = { s:STATE_X = { region_state:AAA = { create_pop = { culture = c size = 10 } } } }").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new();
        app.screen = Screen::Editor;
        app.finder.root = Some(root.clone());
        app.root = root.join("mod");
        app.inspector.select("STATE_X".into(), vec![("AAA".into(), "Aland".into())], None);
        for _ in 0..3 { let _ = ctx.run(Default::default(), |ctx| app.editor(ctx)); }
        assert_eq!(app.inspector.state().sources.len(), 1);
        app.inspect_edit(inspector::Change { key: "STATE_X".into(), op: pops::Op::Resize { culture: "c".into(), religion: None, size: 25, owner: None } });
        let _ = ctx.run(Default::default(), |ctx| app.editor(ctx));
        assert!(app.msg.is_empty(), "{}", app.msg);
        assert!(fs::read_to_string(root.join("mod/common/history/pops/a.txt")).unwrap().contains("size = 25"));
        assert!(fs::read_to_string(&file).unwrap().contains("size = 10"));
        assert_eq!(app.inspector.state().sources[0].pops[0].size, 25);
    }
}
