//! Inspector for a country or a strategic region. Data is gathered in the background with
//! mod-over-game rules; edits change only the bytes concerned, in a copy inside the mod.
use crate::{index, inspector::{self, Inspector}, jump::{self, Kind}, mapview, pops::{self, Dim, Write}, theme::{self, Hand}};
use eframe::egui::{self, RichText};
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, fs, ops::Range, path::{Path, PathBuf}, sync::mpsc};

/// What a click on the map asks to inspect.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    /// State key and the tag holding the clicked part.
    State(String, Option<String>),
    /// Tag and name.
    Country(String, String),
    Region(String),
}

// ---------- script as a tree ----------

/// `key = value`, `key = { .. }` or a bare list item. Positions are bytes.
pub struct Node { pub key: String, pub start: usize, pub end: usize, pub value: String,
    pub(crate) value_at: Range<usize>, open: usize, pub(crate) close: usize, pub(crate) block: bool, pub(crate) kids: Vec<Node> }

fn nodes(text: &str, t: &[Range<usize>], i: &mut usize) -> Vec<Node> {
    let word = |i: usize| t.get(i).map_or("", |r| &text[r.clone()]);
    let mut out = vec![];
    while *i < t.len() && word(*i) != "}" {
        let start = t[*i].start;
        let mut n = Node { key: String::new(), start, end: t[*i].end, value: String::new(), value_at: start..t[*i].end, open: 0, close: 0, block: false, kids: vec![] };
        if word(*i) != "{" {
            n.key = word(*i).to_owned();
            *i += 1;
            if word(*i) == "?" && word(*i + 1) == "=" { *i += 1; }
            if word(*i) != "=" { n.value = n.key.clone(); out.push(n); continue; }
            *i += 1;
        }
        let Some(r) = t.get(*i) else { break };
        if word(*i) == "{" {
            n.block = true;
            n.open = r.start;
            *i += 1;
            n.kids = nodes(text, t, i);
            n.close = t.get(*i).map_or(text.len(), |r| r.start);
            n.end = (n.close + 1).min(text.len());
        } else {
            n.value = word(*i).trim_matches('"').to_owned();
            n.value_at = r.clone();
            n.end = r.end;
        }
        *i += 1;
        out.push(n);
    }
    out
}

pub fn parse(text: &str) -> Vec<Node> {
    let t = pops::tokens(text);
    let (mut i, mut out) = (0, vec![]);
    while i < t.len() {
        out.extend(nodes(text, &t, &mut i));
        i += 1; // a stray closing brace
    }
    out
}

/// A database key without `REPLACE:` and the like.
pub fn bare(key: &str) -> &str { key.rsplit(':').next().unwrap_or(key) }

pub(crate) fn kid<'a>(n: &'a Node, key: &str) -> Option<&'a Node> { n.kids.iter().find(|k| k.key == key) }

/// Every node below `list`, parents before children.
fn each<'a>(list: &'a [Node], f: &mut dyn FnMut(&'a Node)) {
    for n in list { f(n); each(&n.kids, f); }
}

/// Files of one folder in load order: a later one wins.
pub fn files(game: &Path, mod_root: &Path, dir: &str) -> Vec<PathBuf> {
    let (mut base, mut ours) = (vec![], vec![]);
    if !index::replaced(mod_root).iter().any(|p| p == dir) { mapview::files(&game.join(dir), "txt", &mut base); }
    mapview::files(&mod_root.join(dir), "txt", &mut ours);
    base.retain(|p| !ours.iter().any(|o| o.file_name() == p.file_name()));
    base.sort();
    ours.sort();
    base.into_iter().chain(ours).collect()
}

pub(crate) struct Doc { pub(crate) path: PathBuf, pub(crate) text: String, pub(crate) nodes: Vec<Node> }

pub(crate) fn docs(game: &Path, mod_root: &Path, dir: &str) -> Vec<Doc> {
    files(game, mod_root, dir).into_iter().filter_map(|path| {
        let text = pops::read(&path).ok()?;
        let nodes = parse(&text);
        Some(Doc { path, text, nodes })
    }).collect()
}

/// The entry of a database folder that counts: the last one named `key` holding `field`.
fn definition<'a>(docs: &'a [Doc], key: &str, field: &str) -> Option<(usize, &'a Node)> {
    docs.iter().enumerate().flat_map(|(i, d)| d.nodes.iter().map(move |n| (i, n)))
        .filter(|(_, n)| n.block && bare(&n.key) == key && kid(n, field).is_some()).last()
}

/// The `c:TAG = { }` blocks of a history folder, in load order.
pub(crate) fn country_blocks<'a>(docs: &'a [Doc], tag: &str) -> Vec<(usize, &'a Node)> {
    let want = format!("c:{tag}");
    let mut out = vec![];
    for (i, d) in docs.iter().enumerate() {
        for top in &d.nodes {
            if top.key == want && top.block { out.push((i, top)); }
            out.extend(top.kids.iter().filter(|n| n.key == want && n.block).map(|n| (i, n)));
        }
    }
    out
}

// ---------- reading ----------

/// Laws in the order they are defined, each with its group.
fn law_list(laws: &[Doc]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for n in laws.iter().flat_map(|d| &d.nodes) {
        let Some(group) = kid(n, "group") else { continue };
        let law = bare(&n.key);
        match out.iter_mut().find(|l| l.0 == law) { Some(l) => l.1 = group.value.clone(), None => out.push((law.to_owned(), group.value.clone())) }
    }
    out
}

/// Follows `activate_law` and `set_social_hierarchy` through a country's history, including scripted effects it calls.
fn activate<'a>(list: &'a [Node], effects: &HashMap<&str, &'a Node>, groups: &HashMap<&str, &str>, active: &mut HashMap<String, String>, hierarchy: &mut Option<String>, depth: usize) {
    for n in list {
        if n.key == "set_social_hierarchy" {
            *hierarchy = Some(bare(&n.value).to_owned());
        } else if n.key == "activate_law" {
            let law = n.value.trim_start_matches("law_type:");
            if let Some(g) = groups.get(law) { active.insert((*g).to_owned(), law.to_owned()); }
        } else if n.value == "yes" && depth < 8 {
            if let Some(e) = effects.get(n.key.as_str()) { activate(&e.kids, effects, groups, active, hierarchy, depth + 1); }
        } else if n.block && !matches!(n.key.as_str(), "else" | "else_if" | "limit") && !n.key.starts_with("c:") {
            activate(&n.kids, effects, groups, active, hierarchy, depth);
        }
    }
}

/// What is known about a country at game start, for `is_visible` triggers.
struct Known<'a> { tag: &'a str, hierarchy: Option<&'a str>, primary: &'a [String], laws: HashSet<&'a str>, triggers: HashMap<&'a str, &'a Node> }

/// `None` means the trigger depends on something not known here.
fn all(results: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut sure = true;
    for r in results { match r { Some(false) => return Some(false), None => sure = false, Some(true) => {} } }
    sure.then_some(true)
}
fn any(results: impl Iterator<Item = Option<bool>>) -> Option<bool> { all(results.map(|r| r.map(|b| !b))).map(|b| !b) }

/// Each line of a trigger block, judged.
fn results<'a>(n: &'a Node, known: &'a Known<'a>, depth: usize) -> impl Iterator<Item = Option<bool>> + 'a {
    n.kids.iter().map(move |k| check(k, known, depth))
}

fn check<'a>(n: &'a Node, known: &'a Known<'a>, depth: usize) -> Option<bool> {
    let value = bare(&n.value);
    match n.key.as_str() {
        "AND" => all(results(n, known, depth)),
        "OR" => any(results(n, known, depth)),
        "NOT" | "NOR" => any(results(n, known, depth)).map(|b| !b),
        "NAND" => all(results(n, known, depth)).map(|b| !b),
        "always" => Some(n.value == "yes"),
        "has_social_hierarchy" => Some(known.hierarchy == Some(value)),
        "country_has_primary_culture" if n.value.starts_with("cu:") => Some(known.primary.iter().any(|c| c == value)),
        "has_law" => Some(known.laws.contains(value)),
        "this" | "THIS" if n.value.starts_with("c:") => Some(value == known.tag),
        key if key.starts_with("c:") && n.value.eq_ignore_ascii_case("this") => Some(bare(key) == known.tag),
        key => {
            let t = known.triggers.get(key).filter(|_| depth < 8 && !n.block)?;
            all(results(t, known, depth + 1)).map(|b| b == (n.value == "yes"))
        }
    }
}

/// The `c:` tags a block is about: named in its own values or its `limit`.
fn tags_of(n: &Node) -> Vec<String> {
    if n.key.starts_with("c:") { return vec![n.key.clone()]; }
    let mut out: Vec<String> = n.kids.iter().filter(|k| !k.block && k.value.starts_with("c:")).map(|k| k.value.clone()).collect();
    if let Some(limit) = kid(n, "limit") {
        each(&limit.kids, &mut |k| {
            if k.value.starts_with("c:") { out.push(k.value.clone()); }
            if k.key.starts_with("c:") { out.push(k.key.clone()); }
        });
    }
    out
}

/// Journal entries that `add_journal_entry` gives to `want` (`c:TAG`).
fn added(n: &Node, inherited: &[String], want: &str, out: &mut BTreeSet<String>) {
    if !n.block { return; }
    let mine = tags_of(n);
    let tags: &[String] = if mine.is_empty() { inherited } else { &mine };
    if n.key == "add_journal_entry" && tags.iter().any(|t| t == want) {
        if let Some(t) = kid(n, "type") { out.insert(t.value.trim_start_matches("je:").to_owned()); }
    }
    for k in &n.kids { added(k, tags, want, out); }
}

/// The starting ruler's `create_character`, if the history defines one.
fn ruler<'a>(history: &'a [Doc], templates: &[Doc], tag: &str) -> Option<(usize, &'a Node)> {
    let leads = |n: &Node| kid(n, "ruler").is_some_and(|r| r.value == "yes");
    let mut found = None;
    for (i, block) in country_blocks(history, tag) {
        each(&block.kids, &mut |n| {
            if n.key != "create_character" { return; }
            let by_template = kid(n, "template").and_then(|t| templates.iter().flat_map(|d| &d.nodes).filter(|x| bare(&x.key) == t.value).last());
            if leads(n) || by_template.is_some_and(|t| leads(t)) { found = Some((i, n)); }
        });
    }
    found
}

pub struct Country {
    /// Culture, religion if written, and size of every pop.
    census: Vec<(String, Option<String>, u64)>,
    /// Journal entry and why it is listed.
    journal: Vec<(String, &'static str)>,
    /// Group, the law in force, and whether it is only the group's first.
    laws: Vec<(String, String, bool)>,
    options: BTreeMap<String, Vec<String>>,
    primary: Vec<String>,
    ruler: Option<Vec<(String, String)>>,
}
pub struct Region { states: Vec<String>, all: Vec<String>, path: Option<PathBuf> }
pub enum Body { Country(Country), Region(Region) }
pub struct Info { body: Body, names: HashMap<String, String> }

fn country(game: &Path, mod_root: &Path, tag: &str) -> Country {
    let region_state = format!("region_state:{tag}");
    let mut census = vec![];
    for d in docs(game, mod_root, "common/history/pops") {
        each(&d.nodes, &mut |n| {
            if n.key != region_state { return; }
            each(&n.kids, &mut |p| {
                if p.key != "create_pop" { return; }
                let Some(culture) = kid(p, "culture") else { return };
                let Some(size) = kid(p, "size").and_then(|s| s.value.parse::<u64>().ok()) else { return };
                let religion = kid(p, "religion").map(|r| r.value.trim_start_matches("rel:").to_owned());
                census.push((culture.value.trim_start_matches("cu:").to_owned(), religion, size));
            });
        });
    }

    let law_docs = docs(game, mod_root, "common/laws");
    let list = law_list(&law_docs);
    let groups: HashMap<&str, &str> = list.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect();
    let effect_docs = docs(game, mod_root, "common/scripted_effects");
    let effects: HashMap<&str, &Node> = effect_docs.iter().flat_map(|d| &d.nodes).filter(|n| n.block).map(|n| (bare(&n.key), n)).collect();
    let history = docs(game, mod_root, "common/history/countries");
    let definitions = docs(game, mod_root, "common/country_definitions");
    let primary: Vec<String> = definition(&definitions, tag, "cultures").and_then(|(_, n)| kid(n, "cultures"))
        .map_or_else(Vec::new, |c| c.kids.iter().map(|k| k.value.clone()).collect());
    let mut hierarchy = definition(&definitions, tag, "social_hierarchy")
        .and_then(|(_, n)| kid(n, "social_hierarchy")).map(|h| bare(&h.value).to_owned());

    let mut active = HashMap::new();
    let global = docs(game, mod_root, "common/history/global");
    for (_, block) in country_blocks(&global, tag).into_iter().chain(country_blocks(&history, tag)) {
        activate(&block.kids, &effects, &groups, &mut active, &mut hierarchy, 0);
    }

    // Groups tied to a social hierarchy, and laws hidden by their own trigger.
    let group_docs = docs(game, mod_root, "common/law_groups");
    let linked: HashMap<&str, &str> = group_docs.iter().flat_map(|d| &d.nodes)
        .filter_map(|n| kid(n, "linked_social_hierarchy").map(|h| (bare(&n.key), bare(&h.value)))).collect();
    let trigger_docs = docs(game, mod_root, "common/scripted_triggers");
    let known = Known { tag, hierarchy: hierarchy.as_deref(), primary: &primary, laws: active.values().map(String::as_str).collect(),
        triggers: trigger_docs.iter().flat_map(|d| &d.nodes).filter(|n| n.block).map(|n| (bare(&n.key), n)).collect() };
    let defined: HashMap<&str, &Node> = law_docs.iter().flat_map(|d| &d.nodes).filter(|n| n.block).map(|n| (bare(&n.key), n)).collect();

    let mut options: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (law, group) in &list {
        // A law the history puts in force is shown whatever its conditions say.
        let in_force = active.get(group) == Some(law);
        let group_fits = linked.get(group.as_str()).is_none_or(|h| known.hierarchy == Some(*h)) || active.contains_key(group);
        let visible = defined.get(law.as_str()).and_then(|n| kid(n, "is_visible"))
            .is_none_or(|v| all(v.kids.iter().map(|k| check(k, &known, 0))) != Some(false));
        if in_force || (group_fits && visible) { options.entry(group.clone()).or_default().push(law.clone()); }
    }
    drop(known);
    let laws = options.iter().map(|(group, all)| match active.get(group) {
        Some(law) => (group.clone(), law.clone(), false),
        None => (group.clone(), all[0].clone(), true),
    }).collect();

    let characters = docs(game, mod_root, "common/history/characters");
    let templates = docs(game, mod_root, "common/character_templates");
    let ruler = ruler(&characters, &templates, tag)
        .map(|(_, n)| n.kids.iter().filter(|k| !k.block && k.key != "ruler").map(|k| (k.key.clone(), k.value.clone())).collect());

    let want = format!("c:{tag}");
    let mut given = BTreeSet::new();
    for dir in ["common/history/countries", "common/history/global", "common/on_actions", "common/country_definitions"] {
        for d in docs(game, mod_root, dir) {
            for n in &d.nodes { added(n, &[], &want, &mut given); }
        }
    }
    let mut journal: Vec<(String, &'static str)> = given.iter().map(|j| (j.clone(), "added by script")).collect();
    for d in docs(game, mod_root, "common/journal_entries") {
        for n in d.nodes.iter().filter(|n| n.block) {
            let mut names_tag = false;
            each(&n.kids, &mut |k| names_tag |= k.key == want || k.value == want);
            let id = bare(&n.key);
            if names_tag && !journal.iter().any(|j| j.0 == id) { journal.push((id.to_owned(), "mentions tag")); }
        }
    }
    Country { census, journal, laws, options, primary, ruler }
}

fn region(game: &Path, mod_root: &Path, key: &str) -> Region {
    let regions = docs(game, mod_root, "common/strategic_regions");
    let found = definition(&regions, key, "states");
    let states = found.and_then(|(_, n)| kid(n, "states")).map_or_else(Vec::new, |s| s.kids.iter().map(|k| k.value.clone()).collect());
    let path = found.map(|(i, _)| regions[i].path.clone());
    let mut all = BTreeSet::new();
    for d in docs(game, mod_root, "map_data/state_regions") {
        if d.path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("99_seas")) { continue; }
        all.extend(d.nodes.iter().filter(|n| n.block).map(|n| bare(&n.key).to_owned()));
    }
    Region { states, all: all.into_iter().collect(), path }
}

fn load(game: &Path, mod_root: &Path, target: &Target) -> Option<Info> {
    let body = match target {
        Target::Country(tag, _) => Body::Country(country(game, mod_root, tag)),
        Target::Region(key) => Body::Region(region(game, mod_root, key)),
        Target::State(..) => return None,
    };
    let mut wanted: HashSet<&str> = HashSet::new();
    match &body {
        Body::Country(c) => {
            wanted.extend(c.journal.iter().map(|j| j.0.as_str()));
            for (group, all) in &c.options { wanted.insert(group); wanted.extend(all.iter().map(String::as_str)); }
            if let Some(r) = &c.ruler { wanted.extend(r.iter().filter(|f| f.0.ends_with("_name")).map(|f| f.1.as_str())); }
        }
        Body::Region(r) => wanted.extend(r.all.iter().chain(&r.states).map(String::as_str)),
    }
    if let Target::Region(key) = target { wanted.insert(key); }
    let mut names = HashMap::new();
    for path in jump::ordered(game, mod_root, Kind::Localization) {
        let Ok(text) = pops::read(&path) else { continue };
        for (key, at, _) in jump::keys(Kind::Localization, &text) {
            if wanted.contains(key) { if let Some(v) = pops::quoted(&text, at) { names.insert(key.to_owned(), text[v].to_owned()); } }
        }
    }
    drop(wanted);
    Some(Info { body, names })
}

// ---------- writing ----------

#[derive(Debug, Clone)]
pub enum Edit {
    Law { group: String, law: String },
    Cultures(Vec<String>),
    Ruler { field: String, value: String },
    States(Vec<String>),
}

/// Makes a list block hold `want`, leaving what stays where it is.
pub(crate) fn relist(text: &str, block: &Node, want: &[String]) -> Vec<(Range<usize>, String)> {
    let mut edits = vec![];
    for k in block.kids.iter().filter(|k| !want.contains(&k.value)) {
        let start = text[..k.start].trim_end_matches([' ', '\t']).len();
        let rest = &text[k.end..];
        let after = rest.trim_start_matches([' ', '\t']);
        let end = if after.starts_with(',') { k.end + rest.len() - after.len() + 1 } else { k.end };
        edits.push((start..end, String::new()));
    }
    let new: Vec<&str> = want.iter().filter(|w| !block.kids.iter().any(|k| k.value == **w)).map(String::as_str).collect();
    if !new.is_empty() {
        let body = &text[block.open + 1..block.close];
        let at = block.open + 1 + body.trim_end().len();
        // Writing after a comment would put the words inside it.
        let commented = body.trim_end().rsplit('\n').next().is_some_and(|l| l.contains('#'));
        let gap = if commented { "\n\t\t" } else { " " };
        let tail = if body.ends_with(char::is_whitespace) { "" } else { " " };
        edits.push((at..at, format!("{gap}{}{tail}", new.join(" "))));
    }
    edits
}

/// Works out the files to write. Nothing is written here.
pub fn plan(game: &Path, mod_root: &Path, target: &Target, edit: &Edit) -> Result<Vec<Write>, String> {
    let write = |d: &Doc, edits: Vec<(Range<usize>, String)>| -> Result<Write, String> {
        Ok(Write { path: pops::in_mod(&d.path, game, mod_root)?, text: pops::apply(&d.text, edits) })
    };
    match (target, edit) {
        (Target::Country(tag, _), Edit::Law { group, law }) => {
            let list = law_list(&docs(game, mod_root, "common/laws"));
            let history = docs(game, mod_root, "common/history/countries");
            let line = format!("activate_law = law_type:{law}");
            if let Some(&(i, block)) = country_blocks(&history, tag).last() {
                let d = &history[i];
                // The new line goes last, so it also overrides what scripted effects set.
                let mut edits: Vec<_> = block.kids.iter()
                    .filter(|k| k.key == "activate_law" && list.iter().any(|l| l.0 == k.value.trim_start_matches("law_type:") && l.1 == *group))
                    .map(|k| (pops::lines(&d.text, &(k.start..k.end)), String::new())).collect();
                edits.push(pops::insert(&d.text, block.close, &[line]));
                return Ok(vec![write(d, edits)?]);
            }
            let path = mod_root.join("common/history/countries/zz_secret_editor_countries.txt");
            let text = if path.exists() { pops::read(&path)? } else { "COUNTRIES = {\n}\n".into() };
            let close = text.rfind('}').ok_or("The new countries file has no closing brace.")?;
            let block = [format!("c:{tag} ?= {{"), format!("\t{line}"), "}".to_owned()];
            let new = pops::apply(&text, vec![pops::insert(&text, close, &block)]);
            Ok(vec![Write { path, text: new }])
        }
        (Target::Country(tag, _), Edit::Cultures(want)) => {
            if want.is_empty() { return Err("A country needs at least one primary culture.".into()); }
            let all = docs(game, mod_root, "common/country_definitions");
            let (i, n) = definition(&all, tag, "cultures").ok_or("This country has no culture list.")?;
            let block = kid(n, "cultures").filter(|c| c.block).ok_or("The culture list is not a block.")?;
            Ok(vec![write(&all[i], relist(&all[i].text, block, want))?])
        }
        (Target::Country(tag, _), Edit::Ruler { field, value }) => {
            let value = value.trim();
            if value.is_empty() || value.contains(['"', '\n', '{', '}', '#', '=']) { return Err("That value cannot be written.".into()); }
            let characters = docs(game, mod_root, "common/history/characters");
            let templates = docs(game, mod_root, "common/character_templates");
            let (i, n) = ruler(&characters, &templates, tag).ok_or("No starting ruler is defined.")?;
            let k = kid(n, field).ok_or("The ruler no longer has that field.")?;
            let written = if value.contains(char::is_whitespace) { format!("\"{value}\"") } else { value.to_owned() };
            Ok(vec![write(&characters[i], vec![(k.value_at.clone(), written)])?])
        }
        (Target::Region(key), Edit::States(want)) => {
            let regions = docs(game, mod_root, "common/strategic_regions");
            let (mine, n) = definition(&regions, key, "states").ok_or("This region has no state list.")?;
            let block = kid(n, "states").filter(|c| c.block).ok_or("The state list is not a block.")?;
            let added: Vec<&String> = want.iter().filter(|w| !block.kids.iter().any(|k| k.value == **w)).collect();
            let mut edits: BTreeMap<usize, Vec<(Range<usize>, String)>> = BTreeMap::new();
            edits.entry(mine).or_default().extend(relist(&regions[mine].text, block, want));
            // A state belongs to one region: take new ones out of their old region.
            let names: BTreeSet<&str> = regions.iter().flat_map(|d| &d.nodes).map(|n| bare(&n.key)).filter(|k| k != key).collect();
            for name in names {
                let Some((i, other)) = definition(&regions, name, "states") else { continue };
                let Some(list) = kid(other, "states").filter(|c| c.block) else { continue };
                if !list.kids.iter().any(|k| added.contains(&&k.value)) { continue; }
                let keep: Vec<String> = list.kids.iter().map(|k| k.value.clone()).filter(|v| !added.contains(&v)).collect();
                edits.entry(i).or_default().extend(relist(&regions[i].text, list, &keep));
            }
            edits.into_iter().filter(|e| !e.1.is_empty()).map(|(i, e)| write(&regions[i], e)).collect()
        }
        _ => Err("That cannot be edited here.".into()),
    }
}

// ---------- panel ----------

pub enum Action { Edit(Target, Edit), OpenRegion(PathBuf, String) }

#[derive(Default)]
pub struct Entity {
    target: Option<Target>,
    info: Option<Info>,
    task: Option<mpsc::Receiver<Option<Info>>>,
    pub stale: bool,
    /// Ruler field being typed in.
    typing: Option<(String, String)>,
    /// Search text of the open "add" list.
    adding: Option<String>,
}

impl Entity {
    pub fn target(&self) -> Option<&Target> { self.target.as_ref() }
    pub fn close(&mut self) -> Option<Action> { let a = self.flush(); *self = Self::default(); a }
    /// Shows something else. Returns what was still being typed.
    pub fn select(&mut self, target: Target) -> Option<Action> {
        let a = self.flush();
        if self.target.as_ref() != Some(&target) { *self = Self::default(); }
        self.target = Some(target);
        self.stale = true;
        a
    }
    fn flush(&mut self) -> Option<Action> {
        let (field, value) = self.typing.take()?;
        let Some(Info { body: Body::Country(c), .. }) = &self.info else { return None };
        let now = c.ruler.as_ref()?.iter().find(|f| f.0 == field)?;
        if now.1 == value { return None; }
        Some(Action::Edit(self.target.clone()?, Edit::Ruler { field, value }))
    }
    pub fn poll(&mut self, ctx: &egui::Context, game: &Path, mod_root: &Path) {
        if let Some(rx) = &self.task {
            match rx.try_recv() {
                Ok(info) => { self.info = info; self.task = None; }
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                Err(_) => self.task = None,
            }
        }
        let Some(target) = self.target.clone() else { return };
        if !self.stale || self.task.is_some() { return; }
        self.stale = false;
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        ctx.request_repaint();
        let (g, m) = (game.to_owned(), mod_root.to_owned());
        std::thread::spawn(move || { let _ = tx.send(load(&g, &m, &target)); });
    }

    pub fn show(&mut self, ctx: &egui::Context, shared: &Inspector) -> Vec<Action> {
        let mut out = vec![];
        let Some(target) = self.target.clone() else { return out };
        let mut close = false;
        let frame = egui::Frame::new().fill(theme::SURFACE).inner_margin(12.0);
        egui::SidePanel::right("inspector").frame(frame).resizable(false).exact_width(400.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Inspector").color(theme::MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = ui.button("×").hand().clicked());
            });
            egui::ScrollArea::vertical().id_salt("entity_scroll").auto_shrink(false).show(ui, |ui| {
                let (title, key) = match &target {
                    Target::Country(tag, name) => (name.clone(), tag.clone()),
                    Target::Region(key) => (self.info.as_ref().and_then(|i| i.names.get(key)).cloned().unwrap_or_else(|| inspector::pretty(key)), key.clone()),
                    Target::State(key, _) => (key.clone(), key.clone()),
                };
                ui.label(RichText::new(title).size(26.0).strong());
                ui.label(RichText::new(key).color(theme::MUTED));
                // Taken out so the sections below can change the rest of the panel.
                let Some(info) = self.info.take() else { ui.spinner(); return };
                if self.task.is_some() { ui.spinner(); }
                match &info.body {
                    Body::Country(c) => self.country_view(ui, shared, &target, c, &info.names, &mut out),
                    Body::Region(r) => self.region_view(ui, &target, r, &info.names, &mut out),
                }
                self.info = Some(info);
            });
        });
        if close { out.extend(self.close()); }
        out
    }

    fn country_view(&mut self, ui: &mut egui::Ui, shared: &Inspector, target: &Target, c: &Country, names: &HashMap<String, String>, out: &mut Vec<Action>) {
        let name = |k: &str| names.get(k).cloned().unwrap_or_else(|| inspector::pretty(k));
        for (dim, title) in [(Dim::Culture, "Cultures"), (Dim::Religion, "Religions")] {
            inspector::section(ui, title, |ui| {
                let mut sums: BTreeMap<&str, u64> = BTreeMap::new();
                for (culture, religion, size) in &c.census {
                    let id = if dim == Dim::Culture { culture.as_str() } else {
                        religion.as_deref().or_else(|| shared.cultures().get(culture).map(String::as_str)).unwrap_or("unknown")
                    };
                    *sums.entry(id).or_default() += size;
                }
                let mut sums: Vec<(&str, u64)> = sums.into_iter().collect();
                sums.sort_by_key(|s| std::cmp::Reverse(s.1));
                let total: u64 = sums.iter().map(|s| s.1).sum();
                let parts: Vec<(egui::Color32, u64)> = sums.iter().map(|s| (shared.color(dim, s.0), s.1)).collect();
                inspector::pie(ui, &parts);
                if sums.is_empty() { ui.label(RichText::new("No pops").color(theme::MUTED)); }
                for (id, n) in sums {
                    ui.horizontal(|ui| {
                        inspector::swatch(ui, shared.color(dim, id));
                        ui.add_sized(egui::vec2(150.0, 24.0), egui::Label::new(shared.name(id)).truncate());
                        ui.label(n.to_string());
                        inspector::percent(ui, n, total);
                    });
                }
            });
        }

        ui.label(RichText::new("Ctrl + click a state to give it to this country. Alt + click gives one province.").color(theme::MUTED));

        inspector::section(ui, "Primary cultures", |ui| {
            for culture in &c.primary {
                ui.horizontal(|ui| {
                    inspector::swatch(ui, shared.color(Dim::Culture, culture));
                    ui.label(shared.name(culture));
                    if ui.button("×").hand().on_hover_text("Remove").clicked() {
                        let rest = c.primary.iter().filter(|x| *x != culture).cloned().collect();
                        out.push(Action::Edit(target.clone(), Edit::Cultures(rest)));
                    }
                });
            }
            if ui.button("+ Add culture").hand().clicked() { self.adding = if self.adding.is_some() { None } else { Some(String::new()) }; }
            if let Some(find) = &mut self.adding {
                let items: Vec<(String, String)> = shared.culture_ids().filter(|x| !c.primary.contains(x)).map(|x| (x.clone(), shared.name(x))).collect();
                if let Some(id) = inspector::pick(ui, "primary", find, "", &items) {
                    let mut all = c.primary.clone();
                    all.push(id);
                    out.push(Action::Edit(target.clone(), Edit::Cultures(all)));
                    self.adding = None;
                }
            }
        });

        inspector::section(ui, "Starting laws", |ui| {
            for (group, law, by_default) in &c.laws {
                ui.label(RichText::new(format!("{}{}", name(group), if *by_default { "  (not set, first law)" } else { "" })).color(theme::MUTED));
                let mut picked = law.clone();
                egui::ComboBox::from_id_salt(("law", group)).width(340.0).truncate().selected_text(name(law)).show_ui(ui, |ui| {
                    for option in c.options.get(group).into_iter().flatten() { ui.selectable_value(&mut picked, option.clone(), name(option)).hand(); }
                });
                if picked != *law { out.push(Action::Edit(target.clone(), Edit::Law { group: group.clone(), law: picked })); }
            }
        });

        inspector::section(ui, "Starting ruler", |ui| {
            match &c.ruler {
                None => { ui.label(RichText::new("Not defined").color(theme::MUTED)); }
                Some(fields) => for (field, value) in fields {
                    let shown = names.get(value).map_or_else(|| field.clone(), |n| format!("{field}  ({n})"));
                    ui.label(RichText::new(shown).color(theme::MUTED));
                    let mine = self.typing.as_ref().is_some_and(|t| t.0 == *field);
                    let mut text = if mine { self.typing.as_ref().map_or_else(String::new, |t| t.1.clone()) } else { value.clone() };
                    let id = egui::Id::new(("ruler", target_key(target), field));
                    let r = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(340.0));
                    if r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) { self.typing = None; continue; }
                    if r.has_focus() || r.changed() { self.typing = Some((field.clone(), text)); }
                    else if mine {
                        self.typing = None;
                        if text != *value { out.push(Action::Edit(target.clone(), Edit::Ruler { field: field.clone(), value: text })); }
                    }
                },
            }
        });

        inspector::section(ui, "Journal entries", |ui| {
            if c.journal.is_empty() { ui.label(RichText::new("None found").color(theme::MUTED)); }
            for (id, why) in &c.journal {
                ui.label(name(id));
                ui.label(RichText::new(format!("{id}, {why}")).small().color(theme::MUTED));
            }
        });
    }

    fn region_view(&mut self, ui: &mut egui::Ui, target: &Target, r: &Region, names: &HashMap<String, String>, out: &mut Vec<Action>) {
        let name = |k: &str| names.get(k).cloned().unwrap_or_else(|| inspector::pretty(k));
        let Target::Region(key) = target else { return };
        if let Some(path) = &r.path {
            if theme::main_button(ui, "Open strategic region file") { out.push(Action::OpenRegion(path.clone(), key.clone())); }
        }
        inspector::section(ui, "States", |ui| {
            ui.label(RichText::new(format!("{} states", r.states.len())).color(theme::MUTED));
            if ui.button("+ Add state").hand().clicked() { self.adding = if self.adding.is_some() { None } else { Some(String::new()) }; }
            if let Some(find) = &mut self.adding {
                let items: Vec<(String, String)> = r.all.iter().filter(|s| !r.states.contains(s)).map(|s| (s.clone(), name(s))).collect();
                if let Some(id) = inspector::pick(ui, "states", find, "", &items) {
                    let mut all = r.states.clone();
                    all.push(id);
                    out.push(Action::Edit(target.clone(), Edit::States(all)));
                    self.adding = None;
                }
            }
            for state in &r.states {
                ui.horizontal(|ui| {
                    if ui.button("×").hand().on_hover_text("Remove from region").clicked() {
                        let rest = r.states.iter().filter(|x| *x != state).cloned().collect();
                        out.push(Action::Edit(target.clone(), Edit::States(rest)));
                    }
                    ui.label(name(state)).on_hover_text(state);
                });
            }
        });
    }
}

fn target_key(t: &Target) -> &str {
    match t { Target::State(k, _) | Target::Region(k) => k, Target::Country(tag, _) => tag }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_applicable_laws_are_listed() {
        let root = std::env::temp_dir().join("se_visible_test");
        let _ = fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        let put = |file: &str, text: &str| { let p = game.join(file); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); };
        put("common/law_groups/g.txt", "edo = { linked_social_hierarchy = h_edo }");
        put("common/laws/l.txt", "law_e = { group = edo }\nlaw_a = { group = g }\nlaw_j = { group = g is_visible = { c:JAP ?= this } }");
        put("common/country_definitions/c.txt", "JAP = { social_hierarchy = h_edo cultures = { japanese } }\nGBR = { cultures = { british } }");
        let groups = |tag: &str| country(&game, &ours, tag).options.into_iter().collect::<Vec<_>>();
        assert_eq!(groups("JAP"), [("edo".to_owned(), vec!["law_e".to_owned()]), ("g".to_owned(), vec!["law_a".to_owned(), "law_j".to_owned()])]);
        assert_eq!(groups("GBR"), [("g".to_owned(), vec!["law_a".to_owned()])]);
    }

    #[test]
    fn edits_lists_laws_and_states_in_the_mod() {
        let root = std::env::temp_dir().join("se_entity_test");
        let _ = fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        let put = |file: &str, text: &str| { let p = game.join(file); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); };
        put("common/laws/l.txt", "law_a = { group = g }\nlaw_b = { group = g }\nlaw_c = { group = h }");
        put("common/scripted_effects/e.txt", "start = { activate_law = law_type:law_b }");
        put("common/history/countries/c.txt", "COUNTRIES = {\n\tc:AAA ?= {\n\t\tstart = yes\n\t\tadd_journal_entry = { type = je_x }\n\t}\n}\n");
        put("common/strategic_regions/r.txt", "r1 = { states = { STATE_A } }\nr2 = { states = { STATE_B STATE_C } }");
        let c = country(&game, &ours, "AAA");
        assert_eq!(c.laws, [("g".to_owned(), "law_b".to_owned(), false), ("h".to_owned(), "law_c".to_owned(), true)]);
        assert_eq!(c.journal, [("je_x".to_owned(), "added by script")]);

        let target = Target::Country("AAA".into(), "A".into());
        let w = plan(&game, &ours, &target, &Edit::Law { group: "g".into(), law: "law_a".into() }).unwrap();
        assert_eq!(w[0].path, ours.join("common/history/countries/c.txt"));
        assert!(w[0].text.contains("\t\tactivate_law = law_type:law_a\n\t}"), "{}", w[0].text);

        let w = plan(&game, &ours, &Target::Region("r1".into()), &Edit::States(vec!["STATE_A".into(), "STATE_B".into()])).unwrap();
        assert_eq!(w[0].text, "r1 = { states = { STATE_A STATE_B } }\nr2 = { states = { STATE_C } }");

        let text = "cultures = { a, b, c }";
        let list = parse(text);
        assert_eq!(list[0].kids.iter().map(|k| k.value.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(pops::apply(text, relist(text, &list[0], &["a".to_owned(), "c".to_owned()])), "cultures = { a, c }");
        assert_eq!(crate::inspector::pretty("north_german"), "North german");
    }
}
