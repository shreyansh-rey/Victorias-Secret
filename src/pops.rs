//! A state's pops and name: reading them with mod-over-game rules, and writing edits into the mod only.
//! Edits replace just the bytes concerned, so comments and layout survive.
use crate::{jump::{self, Kind}, mapview};
use std::{fs, ops::Range, path::{Path, PathBuf}};

pub const BOM: char = '\u{feff}';
const NEW_POPS: &str = "common/history/pops/zz_secret_editor_pops.txt";
const NEW_LOC: &str = "localization/english/map/states_l_english.yml";

#[derive(Clone, Debug)]
pub struct Pop { pub owner: String, pub culture: String, pub religion: Option<String>, pub size: u64, size_at: Range<usize>, block: Range<usize> }

/// What one file says about a state. Positions are bytes of `text`, which has no BOM.
pub struct Source { path: PathBuf, text: String, pub pops: Vec<Pop>,
    /// Closing brace of the state block, and of each owner block inside it.
    close: Option<usize>, owners: Vec<(String, usize)> }

#[derive(Default)]
pub struct State { pub key: String, pub sources: Vec<Source>, pub name: String }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dim { Culture, Religion }

#[derive(Debug, Clone)]
pub enum Op {
    Rename(String),
    /// Sets the total of a culture, or of one religion inside it. `owner` `None` means all owners.
    Resize { culture: String, religion: Option<String>, size: u64, owner: Option<String> },
    Add { owner: String, culture: String, religion: Option<String>, size: u64 },
}

/// A file to write: always inside the mod.
pub struct Write { pub path: PathBuf, pub text: String }

/// Words, quoted strings, braces and `=`, without comments.
pub(crate) fn tokens(text: &str) -> Vec<Range<usize>> {
    let (b, mut i, mut out) = (text.as_bytes(), 0, vec![]);
    while i < b.len() {
        let start = i;
        match b[i] {
            b'#' => { while i < b.len() && b[i] != b'\n' { i += 1; } continue; }
            // Some lists are written with commas; they only separate.
            c if c.is_ascii_whitespace() || c == b',' => { i += 1; continue; }
            b'{' | b'}' | b'=' => i += 1,
            b'"' => { i += 1; while i < b.len() && b[i] != b'"' && b[i] != b'\n' { i += 1; } i = (i + 1).min(b.len()); }
            _ => while i < b.len() && !b[i].is_ascii_whitespace() && !b"{}=#\",".contains(&b[i]) { i += 1; },
        }
        out.push(start..i);
    }
    out
}

fn parse(path: PathBuf, text: String, key: &str) -> Source {
    let t = tokens(&text);
    let word = |i: usize| t.get(i).map_or("", |r| &text[r.clone()]);
    let state = format!("s:{key}");
    let (mut pops, mut close, mut owners) = (vec![], None, vec![]);
    // Open blocks: name and the token that named it.
    let mut stack: Vec<(&str, usize)> = vec![];
    let mut pop: Option<(String, Option<String>, Option<(u64, Range<usize>)>)> = None;
    for i in 0..t.len() {
        match word(i) {
            "{" => {
                let (name, at) = if i >= 2 && word(i - 1) == "=" { (word(i - 2), i - 2) } else { ("", i) };
                if name == "create_pop" && stack.iter().any(|s| s.0 == state) { pop = Some(Default::default()); }
                stack.push((name, at));
            }
            "}" => {
                let Some((name, at)) = stack.pop() else { continue };
                if name == state { close = Some(t[i].start); }
                if let Some(tag) = name.strip_prefix("region_state:") {
                    if stack.iter().any(|s| s.0 == state) { owners.push((tag.to_owned(), t[i].start)); }
                }
                if name == "create_pop" {
                    if let Some((culture, religion, Some((size, size_at)))) = pop.take() {
                        let owner = stack.iter().rev().find_map(|s| s.0.strip_prefix("region_state:")).unwrap_or("").to_owned();
                        pops.push(Pop { owner, culture, religion, size, size_at, block: t[at].start..t[i].end });
                    }
                }
            }
            "=" if stack.last().is_some_and(|s| s.0 == "create_pop") => if let Some(p) = &mut pop {
                let value = word(i + 1).trim_matches('"');
                match word(i.wrapping_sub(1)) {
                    "culture" => p.0 = value.trim_start_matches("cu:").to_owned(),
                    "religion" => p.1 = Some(value.trim_start_matches("rel:").to_owned()),
                    "size" => p.2 = value.parse().ok().map(|n| (n, t[i + 1].clone())),
                    _ => {}
                }
            },
            _ => {}
        }
    }
    Source { path, text, pops, close, owners }
}

pub(crate) fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map(|s| s.trim_start_matches(BOM).to_owned()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The quoted value of a localization line starting at `key_at`.
pub(crate) fn quoted(text: &str, key_at: usize) -> Option<Range<usize>> {
    let line = text[key_at..].split(['\r', '\n']).next()?;
    let (a, b) = (line.find('"')?, line.rfind('"')?);
    (b > a).then(|| key_at + a + 1..key_at + b)
}

/// The effective localization file that names `key`, with where the value is.
fn name_file(game: &Path, mod_root: &Path, key: &str) -> Option<(PathBuf, String, Range<usize>)> {
    jump::ordered(game, mod_root, Kind::Localization).into_iter().rev().find_map(|p| {
        let text = read(&p).ok()?;
        if !text.contains(key) { return None; }
        let at = jump::keys(Kind::Localization, &text).find(|k| k.0 == key)?.1;
        let value = quoted(&text, at)?;
        Some((p, text, value))
    })
}

pub fn load(game: &Path, mod_root: &Path, key: &str) -> Result<State, String> {
    let needle = format!("s:{key}");
    let mut sources = vec![];
    for path in jump::ordered(game, mod_root, Kind::Pops) {
        let text = read(&path)?;
        // Cheap test first: most files never mention the state.
        if !text.contains(&needle) { continue; }
        let s = parse(path, text, key);
        if s.close.is_some() { sources.push(s); }
    }
    let name = name_file(game, mod_root, key).map_or_else(|| key.to_owned(), |(_, t, r)| t[r].to_owned());
    Ok(State { key: key.to_owned(), sources, name })
}

/// Where an edit of `path` goes: itself if it is the mod's, else the same place inside the mod.
pub(crate) fn in_mod(path: &Path, game: &Path, mod_root: &Path) -> Result<PathBuf, String> {
    if path.starts_with(mod_root) { return Ok(path.to_owned()); }
    path.strip_prefix(game).map(|rel| mod_root.join(rel)).map_err(|_| "File is outside the game and the mod.".to_owned())
}

/// Splits `total` in proportion to `old`; rounding goes to the largest.
fn share(old: &[u64], total: u64) -> Vec<u64> {
    let sum: u128 = old.iter().map(|&n| n as u128).sum();
    let mut new: Vec<u64> = old.iter().map(|&n| if sum == 0 { 0 } else { (n as u128 * total as u128 / sum) as u64 }).collect();
    if let Some(big) = (0..old.len()).max_by_key(|&i| old[i]) { new[big] += total - new.iter().sum::<u64>(); }
    new
}

pub(crate) fn apply(text: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    let mut out = text.to_owned();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    for (range, new) in edits { out.replace_range(range, &new); }
    out
}

/// The block's range widened to whole lines, when nothing else shares them.
pub(crate) fn lines(text: &str, r: &Range<usize>) -> Range<usize> {
    let start = text[..r.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[r.end..].find('\n').map_or(text.len(), |i| r.end + i + 1);
    if text[start..r.start].trim().is_empty() && text[r.end..end].trim().is_empty() { start..end } else { r.clone() }
}

/// Puts `block` (lines indented from zero) just inside the brace at `close`.
pub(crate) fn insert(text: &str, close: usize, block: &[String]) -> (Range<usize>, String) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let start = text[..close].rfind('\n').map_or(0, |i| i + 1);
    let own_line = text[start..close].trim().is_empty();
    let indent: String = text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let body: String = block.iter().map(|l| format!("{indent}\t{l}{eol}")).collect();
    if own_line { (start..start, body) } else { (close..close, format!("{eol}{body}{indent}")) }
}

fn create_pop(culture: &str, religion: Option<&str>, size: u64) -> Vec<String> {
    let mut out = vec!["create_pop = {".to_owned(), format!("\tculture = {culture}")];
    if let Some(r) = religion { out.push(format!("\treligion = {r}")); }
    out.extend([format!("\tsize = {size}"), "}".to_owned()]);
    out
}

fn wrap(head: String, body: Vec<String>) -> Vec<String> {
    std::iter::once(format!("{head} = {{")).chain(body.into_iter().map(|l| format!("\t{l}"))).chain(["}".to_owned()]).collect()
}

/// The religion a pop really has: its own, else its culture's.
pub fn religion_of<'a>(p: &'a Pop, cultures: &'a Cultures) -> &'a str {
    p.religion.as_deref().or_else(|| cultures.get(&p.culture).map(String::as_str).filter(|r| !r.is_empty())).unwrap_or("unknown")
}

/// Each culture and its religion.
pub type Cultures = std::collections::BTreeMap<String, String>;

/// Works out the files to write for `op`. Nothing is written here.
pub fn plan(state: &State, op: &Op, game: &Path, mod_root: &Path, cultures: &Cultures) -> Result<Vec<Write>, String> {
    let key = &state.key;
    match op {
        Op::Rename(name) => {
            let name = name.trim();
            if name.is_empty() || name.contains(['"', '\n', '\r']) { return Err("A name cannot be empty or hold quotes.".into()); }
            if let Some((path, text, value)) = name_file(game, mod_root, key) {
                return Ok(vec![Write { path: in_mod(&path, game, mod_root)?, text: apply(&text, vec![(value, name.to_owned())]) }]);
            }
            // Not named anywhere: join the file that names the most states.
            let best = jump::ordered(game, mod_root, Kind::Localization).into_iter()
                .filter_map(|p| { let t = read(&p).ok()?; let n = jump::keys(Kind::Localization, &t).filter(|k| k.0.starts_with("STATE_")).count(); (n > 0).then_some((n, p, t)) })
                .max_by_key(|x| (x.1.starts_with(mod_root), x.0));
            let (path, mut text) = match best {
                Some((_, p, t)) => (in_mod(&p, game, mod_root)?, t),
                None => { let p = mod_root.join(NEW_LOC); let t = if p.exists() { read(&p)? } else { "l_english:\n".into() }; (p, t) }
            };
            if !text.ends_with('\n') { text.push('\n'); }
            text += &format!(" {key}: \"{name}\"\n");
            Ok(vec![Write { path, text }])
        }
        Op::Resize { culture, religion, size: total, owner } => {
            let hit = |p: &Pop| p.culture == *culture && owner.as_ref().is_none_or(|o| p.owner == *o) && religion.as_ref().is_none_or(|r| religion_of(p, cultures) == r);
            let old: Vec<u64> = state.sources.iter().flat_map(|s| &s.pops).filter(|p| hit(p)).map(|p| p.size).collect();
            if old.is_empty() { return Err(format!("No pops of {culture} here.")); }
            // All of them zero: give the whole total to the first.
            let new = if old.iter().all(|&n| n == 0) { let mut v = vec![0; old.len()]; v[0] = *total; v } else { share(&old, *total) };
            let mut new = new.into_iter();
            let mut out = vec![];
            for s in &state.sources {
                let edits: Vec<_> = s.pops.iter().filter(|p| hit(p)).filter_map(|p| {
                    let n = new.next()?;
                    if n == p.size { None } else if n == 0 { Some((lines(&s.text, &p.block), String::new())) } else { Some((p.size_at.clone(), n.to_string())) }
                }).collect();
                if !edits.is_empty() { out.push(Write { path: in_mod(&s.path, game, mod_root)?, text: apply(&s.text, edits) }); }
            }
            Ok(out)
        }
        Op::Add { owner, culture, religion, size } => {
            if *size == 0 { return Err("Size must be above zero.".into()); }
            if owner.is_empty() { return Err("This state has no owner to give pops to.".into()); }
            let pop = create_pop(culture, religion.as_deref(), *size);
            // Prefer a file that already has this owner's block; the last one loaded either way.
            let with_owner = state.sources.iter().rev().find_map(|s| s.owners.iter().find(|o| o.0 == *owner).map(|o| (s, o.1)));
            if let Some((s, close)) = with_owner {
                return Ok(vec![Write { path: in_mod(&s.path, game, mod_root)?, text: apply(&s.text, vec![insert(&s.text, close, &pop)]) }]);
            }
            let region = wrap(format!("region_state:{owner}"), pop);
            if let Some((s, close)) = state.sources.iter().rev().find_map(|s| s.close.map(|c| (s, c))) {
                return Ok(vec![Write { path: in_mod(&s.path, game, mod_root)?, text: apply(&s.text, vec![insert(&s.text, close, &region)]) }]);
            }
            let path = mod_root.join(NEW_POPS);
            let text = if path.exists() { read(&path)? } else { "POPS = {\n}\n".into() };
            let close = text.rfind('}').ok_or("The new pops file has no closing brace.")?;
            let block = wrap(format!("s:{key}"), region);
            Ok(vec![Write { path, text: apply(&text, vec![insert(&text, close, &block)]) }])
        }
    }
}

/// Culture and religion ids, each culture's religion, and their English names.
#[derive(Default)]
pub struct Catalog { pub cultures: Cultures, pub religions: Vec<String>, pub names: std::collections::HashMap<String, String>,
    pub culture_colors: Colors, pub religion_colors: Colors }
pub type Colors = std::collections::HashMap<String, [u8; 3]>;

/// The `color` of one database entry, in any of the forms the game writes.
fn entry_color(tokens: &[String]) -> Option<[u8; 3]> {
    let (mut space, mut n) = (String::new(), vec![]);
    mapview::walk(tokens, |path, _, t| if let [_, s @ ("color" | "rgb" | "hsv" | "hsv360")] = path {
        if let Ok(v) = t.parse::<f32>() { space = (*s).to_owned(); n.push(v); }
    });
    Some(mapview::color_of(&space, [*n.first()?, *n.get(1)?, *n.get(2)?]))
}

pub fn catalog(game: &Path, mod_root: &Path) -> Result<Catalog, String> {
    let roots = [game, mod_root];
    let mut c = Catalog::default();
    for tokens in mapview::entries(roots, "common/cultures")? {
        c.cultures.entry(tokens[0].clone()).or_default();
        if let Some(color) = entry_color(&tokens) { c.culture_colors.insert(tokens[0].clone(), color); }
        mapview::walk(&tokens, |path, field, t| if path.len() == 1 && field == "religion" { c.cultures.insert(path[0].to_owned(), t.to_owned()); });
    }
    for tokens in mapview::entries(roots, "common/religions")? {
        if let Some(color) = entry_color(&tokens) { c.religion_colors.insert(tokens[0].clone(), color); }
        c.religions.push(tokens[0].clone());
    }
    c.religions.sort();
    for path in jump::ordered(game, mod_root, Kind::Localization) {
        let Ok(text) = read(&path) else { continue };
        for (key, at, _) in jump::keys(Kind::Localization, &text) {
            if c.cultures.contains_key(key) || c.religions.iter().any(|r| r == key) {
                if let Some(v) = quoted(&text, at) { c.names.insert(key.to_owned(), text[v].to_owned()); }
            }
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POPS: &str = "POPS = {\r\n\ts:STATE_A = {\r\n\t\tregion_state:AAA = {\r\n\t\t\tcreate_pop = { # keep\r\n\t\t\t\tculture = german\r\n\t\t\t\tsize = 300\r\n\t\t\t}\r\n\t\t\tcreate_pop = {\r\n\t\t\t\tculture = german\r\n\t\t\t\treligion = catholic\r\n\t\t\t\tsize = 100\r\n\t\t\t}\r\n\t\t}\r\n\t}\r\n\ts:STATE_AB = {\r\n\t\tregion_state:AAA = { create_pop = { culture = german size = 7 } }\r\n\t}\r\n}\r\n";

    fn resize(religion: Option<&str>, size: u64, owner: Option<&str>) -> Op {
        Op::Resize { culture: "german".into(), religion: religion.map(str::to_owned), size, owner: owner.map(str::to_owned) }
    }

    #[test]
    fn colors_in_each_form() {
        let t = |s: &str| entry_color(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(t("a = { color = { 1.0 0 0 } }"), Some([255, 0, 0]));
        assert_eq!(t("a = { color = rgb { 10 20 30 } }"), Some([10, 20, 30]));
        assert_eq!(t("a = { color = hsv { 0 0 1 } }"), Some([255, 255, 255]));
        assert_eq!(t("a = { religion = x }"), None);
    }

    #[test]
    fn edits_go_to_the_mod_and_keep_the_rest() {
        let root = std::env::temp_dir().join("se_pops_test");
        let _ = fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        let put = |file: &str, text: &str| { let p = game.join(file); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); };
        put("common/history/pops/a.txt", &format!("{BOM}{POPS}"));
        put("localization/english/map/states_l_english.yml", "\u{feff}l_english:\n STATE_A:0 \"Old\" # note\n STATE_B:0 \"Bee\"\n");
        let none: Cultures = [("german".to_owned(), "protestant".to_owned())].into();
        let state = load(&game, &ours, "STATE_A").unwrap();
        assert_eq!((state.name.as_str(), state.sources[0].pops.len()), ("Old", 2));
        let run = |op: Op| { let mut w = plan(&state, &op, &game, &ours, &none).unwrap(); assert_eq!(w.len(), 1); w.remove(0) };

        let w = run(resize(None, 800, None));
        assert_eq!(w.path, ours.join("common/history/pops/a.txt"));
        assert_eq!(w.text, POPS.replace("size = 300", "size = 600").replace("size = 100", "size = 200"));
        // Religion left out means the culture's religion.
        let w = run(resize(Some("protestant"), 50, None));
        assert_eq!(w.text, POPS.replace("size = 300", "size = 50"));
        // One owner's edit leaves the others alone.
        assert!(plan(&state, &resize(None, 9, Some("BBB")), &game, &ours, &none).is_err());
        let w = run(resize(None, 800, Some("AAA")));
        assert!(w.text.contains("size = 600") && w.text.contains("size = 7"));
        let w = run(resize(Some("catholic"), 0, None));
        assert!(!w.text.contains("catholic") && w.text.contains("size = 300") && w.text.contains("size = 7"));

        let add = |owner: &str| Op::Add { owner: owner.into(), culture: "polish".into(), religion: None, size: 5 };
        for owner in ["AAA", "BBB"] {
            let w = run(add(owner));
            let got = parse(w.path, w.text.clone(), "STATE_A");
            assert_eq!(got.pops.len(), 3, "{}", w.text);
            assert!(got.pops.iter().any(|p| p.owner == owner && p.culture == "polish" && p.size == 5));
            assert!(!w.text.replace("\r\n", "").contains('\n'));
        }
        let w = run(Op::Rename("New".into()));
        assert_eq!(w.path, ours.join("localization/english/map/states_l_english.yml"));
        assert_eq!(w.text, "l_english:\n STATE_A:0 \"New\" # note\n STATE_B:0 \"Bee\"\n");
        assert_eq!(fs::read_to_string(game.join("common/history/pops/a.txt")).unwrap(), format!("{BOM}{POPS}"));

        // A state with no pops anywhere gets a new mod file.
        let empty = load(&game, &ours, "STATE_Z").unwrap();
        let w = plan(&empty, &add("AAA"), &game, &ours, &none).unwrap().remove(0);
        assert_eq!(w.path, ours.join(NEW_POPS));
        assert_eq!(parse(w.path, w.text, "STATE_Z").pops.len(), 1);
    }
}
