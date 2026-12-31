//! Map editing: give a state to a country, or move a province between states.
//! Only the bytes concerned change, in copies inside the mod.
use crate::{entity::{self, bare, kid, Doc, Node}, pops::{self, Write}};
use std::{collections::{BTreeMap, HashSet}, ops::Range, path::Path};

/// Files to write and a line to tell the person.
pub type Change = (Vec<Write>, String);
/// Edits per file of one folder.
type Edits = BTreeMap<usize, Vec<(Range<usize>, String)>>;

const HISTORY: &str = "common/history/states";
const REGIONS: &str = "map_data/state_regions";
const NEW_HISTORY: &str = "common/history/states/zz_secret_editor_states.txt";
const POPS: &str = "common/history/pops";
const BUILDINGS: &str = "common/history/buildings";
const FORCES: &str = "common/history/military_formations";

fn values(list: &Node) -> Vec<String> { list.kids.iter().map(|k| k.value.clone()).collect() }
fn has(list: Option<&Node>, p: &str) -> bool { list.is_some_and(|l| l.kids.iter().any(|k| k.value.eq_ignore_ascii_case(p))) }
fn block<'a>(n: &'a Node, key: &str) -> Option<&'a Node> { kid(n, key).filter(|k| k.block) }
/// Whether a list writes its items in quotes.
fn quotes(text: &str, list: &Node) -> bool { list.kids.first().is_some_and(|k| text[k.start..].starts_with('"')) }

fn without(text: &str, list: &Node, p: &str) -> Vec<(Range<usize>, String)> {
    let keep: Vec<String> = values(list).into_iter().filter(|v| !v.eq_ignore_ascii_case(p)).collect();
    entity::relist(text, list, &keep)
}
fn with(text: &str, list: &Node, more: &[String]) -> Vec<(Range<usize>, String)> {
    let quote = quotes(text, list);
    let mut want = values(list);
    want.extend(more.iter().map(|p| if quote { format!("\"{p}\"") } else { p.clone() }));
    entity::relist(text, list, &want)
}

fn owner_of(create: &Node) -> &str { kid(create, "country").map_or("", |c| c.value.as_str()) }

/// The `s:KEY = { }` blocks of the history, with the state's key.
fn state_blocks(history: &[Doc]) -> Vec<(usize, &str, &Node)> {
    let mut out = vec![];
    for (i, d) in history.iter().enumerate() {
        for n in d.nodes.iter().flat_map(|top| std::iter::once(top).chain(&top.kids)) {
            if let Some(key) = n.key.strip_prefix("s:").filter(|_| n.block) { out.push((i, key, n)); }
        }
    }
    out
}

/// Every `create_state` block with its file and state.
fn creates(history: &[Doc]) -> Vec<(usize, &str, &Node)> {
    state_blocks(history).into_iter()
        .flat_map(|(i, key, s)| s.kids.iter().filter(|c| c.key == "create_state" && c.block).map(move |c| (i, key, c)))
        .collect()
}

/// The definition in force of every state region.
fn regions_of(docs: &[Doc]) -> BTreeMap<&str, (usize, &Node)> {
    let mut out = BTreeMap::new();
    for (i, d) in docs.iter().enumerate() {
        for n in d.nodes.iter().filter(|n| n.block && block(n, "provinces").is_some()) { out.insert(bare(&n.key), (i, n)); }
    }
    out
}

fn is_sea(d: &Doc) -> bool { d.path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("99_seas")) }

fn create_lines(owner: &str, provinces: &[String], kind: Option<&str>) -> Vec<String> {
    let mut out = vec!["create_state = {".to_owned(), format!("\tcountry = {owner}"), format!("\towned_provinces = {{ {} }}", provinces.join(" "))];
    if let Some(k) = kind { out.push(format!("\tstate_type = {k}")); }
    out.push("}".to_owned());
    out
}

fn writes(docs: &[Doc], edits: Edits, game: &Path, mod_root: &Path) -> Result<Vec<Write>, String> {
    edits.into_iter().filter(|e| !e.1.is_empty())
        .map(|(i, e)| -> Result<Write, String> { Ok(Write { path: pops::in_mod(&docs[i].path, game, mod_root)?, text: pops::apply(&docs[i].text, e) }) })
        .collect()
}

/// `new` written the way the value at `at` is, quoted or not.
fn requote(text: &str, at: &Range<usize>, new: &str) -> String {
    if text[at.clone()].starts_with('"') { format!("\"{new}\"") } else { new.to_owned() }
}

/// The lines of `text[r]`, with `edits` made and the block's own indentation taken off.
fn lifted(text: &str, r: Range<usize>, edits: &[(Range<usize>, String)]) -> Vec<String> {
    let inside = edits.iter().filter(|e| e.0.start >= r.start && e.0.end <= r.end)
        .map(|e| (e.0.start - r.start..e.0.end - r.start, e.1.clone())).collect();
    let indent: String = text[..r.start].rsplit('\n').next().unwrap_or("").chars().take_while(|c| c.is_whitespace()).collect();
    pops::apply(&text[r], inside).lines().map(|l| l.strip_prefix(indent.as_str()).unwrap_or(l).to_owned()).collect()
}

fn wrap(head: &str, body: Vec<String>) -> Vec<String> {
    std::iter::once(format!("{head} = {{")).chain(body.into_iter().map(|l| format!("\t{l}"))).chain(["}".to_owned()]).collect()
}

/// Where new lines for `state` go in file `i`: its block, else a new one beside `near`'s.
fn place(docs: &[Doc], i: usize, state: &str, near: &str, lines: Vec<String>) -> Result<(Range<usize>, String), String> {
    let d = &docs[i];
    if let Some(s) = d.nodes.iter().flat_map(|top| &top.kids).filter(|s| s.block && s.key == format!("s:{state}")).last() {
        return Ok(pops::insert(&d.text, s.close, &lines));
    }
    let top = d.nodes.iter().find(|t| t.block && t.kids.iter().any(|s| s.key == format!("s:{near}"))).ok_or("No block to add the state to.")?;
    Ok(pops::insert(&d.text, top.close, &wrap(&format!("s:{state}"), lines)))
}

/// Points building ownership at where the part has gone. `moved` holds the starts of the blocks that move.
fn retag(nodes: &[Node], inside: bool, moved: &HashSet<usize>, from: (&str, &str), to: (&str, &str), text: &str, out: &mut Vec<(Range<usize>, String)>) {
    let old = format!("c:{}", from.1);
    for n in nodes {
        let inside = inside || moved.contains(&n.start);
        if let Some(country) = kid(n, "country").filter(|c| n.block && !c.block && c.value == old) {
            let new = || (country.value_at.clone(), requote(text, &country.value_at, &format!("c:{}", to.1)));
            match kid(n, "region") {
                // Owned by a building that is itself in the moving part.
                Some(region) if n.key == "building" && region.value == from.0 => {
                    if from.1 != to.1 { out.push(new()); }
                    if from.0 != to.0 { out.push((region.value_at.clone(), requote(text, &region.value_at, to.0))); }
                }
                // Owned directly by the country that is losing the part.
                _ if inside && from.1 != to.1 && matches!(n.key.as_str(), "country" | "company") => out.push(new()),
                _ => {}
            }
        }
        retag(&n.kids, inside, moved, from, to, text, out);
    }
}

/// Moves everything under `region_state:TAG` of one state. `from` and `to` are (state, tag).
fn move_all(game: &Path, mod_root: &Path, dir: &str, from: (&str, &str), to: (&str, &str)) -> Result<Vec<Write>, String> {
    let docs = entity::docs(game, mod_root, dir);
    let head = format!("region_state:{}", from.1);
    let blocks: Vec<(usize, &Node)> = state_blocks(&docs).into_iter().filter(|s| s.1 == from.0)
        .flat_map(|(i, _, s)| { let head = head.as_str(); s.kids.iter().filter(move |r| r.block && r.key == head).map(move |r| (i, r)) }).collect();
    let mut edits = Edits::new();
    for (i, d) in docs.iter().enumerate() {
        let moved: HashSet<usize> = blocks.iter().filter(|b| b.0 == i).map(|b| b.1.start).collect();
        let mut out = vec![];
        if dir == BUILDINGS { retag(&d.nodes, false, &moved, from, to, &d.text, &mut out); }
        if !out.is_empty() { edits.insert(i, out); }
    }
    for (i, r) in blocks {
        let text = &docs[i].text;
        let out = edits.entry(i).or_default();
        let key = (r.start..r.start + r.key.len(), format!("region_state:{}", to.1));
        if from.0 == to.0 {
            if from.1 != to.1 { out.push(key); }
            continue;
        }
        // Cut the block out, carrying its own edits with it, and put it under the other state.
        let cut = r.start..r.end;
        let mut inner = out.clone();
        if from.1 != to.1 { inner.push(key); }
        let piece = lifted(text, cut.clone(), &inner);
        out.retain(|e| e.0.start < cut.start || e.0.end > cut.end);
        out.push((pops::lines(text, &cut), String::new()));
        out.push(place(&docs, i, to.0, from.0, piece)?);
    }
    writes(&docs, edits, game, mod_root)
}

/// Moves the units raised in a state. A new owner gets them in a new formation of the same type.
fn move_forces(game: &Path, mod_root: &Path, from: (&str, &str), to: (&str, &str)) -> Result<Vec<Write>, String> {
    let docs = entity::docs(game, mod_root, FORCES);
    let here = format!("s:{}", from.0);
    // The new formation's headquarters is the region the state lies in.
    let regions = entity::docs(game, mod_root, "common/strategic_regions");
    let hq = regions.iter().flat_map(|d| &d.nodes).filter(|n| has(block(n, "states"), to.0)).last().map(|n| bare(&n.key));
    let mut edits = Edits::new();
    let mut moved: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, country) in entity::country_blocks(&docs, from.1) {
        let text = &docs[i].text;
        for formation in country.kids.iter().filter(|f| f.key == "create_military_formation" && f.block) {
            let units = || formation.kids.iter().filter(|u| u.key == "combat_unit" && u.block);
            let based = |u: &Node| kid(u, "state_region").is_some_and(|s| s.value == here);
            let leaving: Vec<&Node> = units().filter(|u| based(u)).collect();
            if leaving.is_empty() { continue; }
            let out = edits.entry(i).or_default();
            // Same owner: the units only follow the province to its new state.
            if from.1 == to.1 {
                for u in leaving {
                    if let Some(s) = kid(u, "state_region") { out.push((s.value_at.clone(), requote(text, &s.value_at, &format!("s:{}", to.0)))); }
                }
                continue;
            }
            let mut body = vec![];
            if let Some(t) = kid(formation, "type") { body.push(format!("type = {}", t.value)); }
            match hq {
                Some(r) => body.push(format!("hq_region = sr:{r}")),
                None => if let Some(h) = kid(formation, "hq_region") { body.push(format!("hq_region = {}", h.value)); },
            }
            for u in &leaving { body.extend(lifted(text, u.start..u.end, &[])); }
            moved.entry(i).or_default().extend(wrap("create_military_formation", body));
            // An emptied formation goes, unless other script holds on to it.
            if leaving.len() == units().count() && kid(formation, "save_scope_as").is_none() {
                out.push((pops::lines(text, &(formation.start..formation.end)), String::new()));
            } else {
                for u in leaving { out.push((pops::lines(text, &(u.start..u.end)), String::new())); }
            }
        }
    }
    for (i, lines) in moved {
        let d = &docs[i];
        let theirs = entity::country_blocks(&docs, to.1).into_iter().filter(|b| b.0 == i).last();
        let edit = match theirs {
            Some((_, c)) => pops::insert(&d.text, c.close, &lines),
            None => {
                let old = format!("c:{}", from.1);
                let top = d.nodes.iter().find(|t| t.block && t.kids.iter().any(|k| k.key == old)).ok_or("No block to add the country to.")?;
                let mut country = wrap("", lines);
                country[0] = format!("c:{} ?= {{", to.1);
                pops::insert(&d.text, top.close, &country)
            }
        };
        edits.entry(i).or_default().push(edit);
    }
    writes(&docs, edits, game, mod_root)
}

/// A province leaving a part that stays takes an equal share of its pops: one part in `parts`.
fn share_pops(game: &Path, mod_root: &Path, from: (&str, &str), to: (&str, &str), parts: u64) -> Result<Vec<Write>, String> {
    let docs = entity::docs(game, mod_root, POPS);
    let (head, new_head) = (format!("region_state:{}", from.1), format!("region_state:{}", to.1));
    let mut edits = Edits::new();
    let mut moved: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, key, s) in state_blocks(&docs) {
        if key != from.0 { continue; }
        for pop in s.kids.iter().filter(|r| r.block && r.key == head).flat_map(|r| &r.kids).filter(|p| p.key == "create_pop" && p.block) {
            let Some(size) = kid(pop, "size") else { continue };
            let Ok(all) = size.value.parse::<u64>() else { continue };
            let part = all / parts.max(1);
            if part == 0 { continue; }
            edits.entry(i).or_default().push((size.value_at.clone(), (all - part).to_string()));
            moved.entry(i).or_default().extend(lifted(&docs[i].text, pop.start..pop.end, &[(size.value_at.clone(), part.to_string())]));
        }
    }
    for (i, lines) in moved {
        let existing = state_blocks(&docs).into_iter().filter(|s| s.0 == i && s.1 == to.0)
            .flat_map(|s| &s.2.kids).filter(|r| r.block && r.key == new_head).last();
        let edit = match existing {
            Some(r) => pops::insert(&docs[i].text, r.close, &lines),
            None => place(&docs, i, to.0, from.0, wrap(&new_head, lines))?,
        };
        edits.entry(i).or_default().push(edit);
    }
    writes(&docs, edits, game, mod_root)
}

/// Gives one province to `tag`, splitting the state if its owner keeps the rest.
pub fn split(game: &Path, mod_root: &Path, state: &str, province: &str, tag: &str) -> Result<Change, String> {
    let history = entity::docs(game, mod_root, HISTORY);
    let all = creates(&history);
    let new = format!("c:{tag}");
    let Some(&(i, key, source)) = all.iter().find(|c| has(block(c.2, "owned_provinces"), province)) else {
        return Err("Nobody owns this province yet. Ctrl + click gives all unowned land of the state.".into());
    };
    if owner_of(source) == new { return Ok((vec![], format!("{tag} already owns this."))); }
    let list = block(source, "owned_provinces").ok_or("The owner's province list is not a block.")?;
    // The last province of a part is the whole part.
    if list.kids.len() <= 1 { return owner(game, mod_root, state, province, tag); }
    let old = owner_of(source).trim_start_matches("c:").to_owned();
    let moved = [province.to_owned()];
    let mut edits = Edits::new();
    edits.entry(i).or_default().extend(without(&history[i].text, list, province));
    if let Some(&(j, _, target)) = all.iter().find(|c| c.1 == key && owner_of(c.2) == new) {
        let theirs = block(target, "owned_provinces").ok_or("The new owner's province list is not a block.")?;
        edits.entry(j).or_default().extend(with(&history[j].text, theirs, &moved));
    } else {
        let lines = create_lines(&new, &moved, kid(source, "state_type").map(|k| k.value.as_str()));
        let (j, _, s) = state_blocks(&history).into_iter().filter(|s| s.1 == key).last().ok_or("This state has no history block.")?;
        edits.entry(j).or_default().push(pops::insert(&history[j].text, s.close, &lines));
    }
    let mut files = writes(&history, edits, game, mod_root)?;
    files.extend(share_pops(game, mod_root, (key, &old), (key, tag), list.kids.len() as u64)?);
    Ok((files, format!("{province} given to {tag}, with its share of pops. Buildings stay with {old}.")))
}

/// Gives the part of a state holding `province` to `tag`. `state` is used when nobody owns it yet.
pub fn owner(game: &Path, mod_root: &Path, state: &str, province: &str, tag: &str) -> Result<Change, String> {
    let history = entity::docs(game, mod_root, HISTORY);
    let all = creates(&history);
    let new = format!("c:{tag}");
    let mut edits = Edits::new();
    if let Some(&(i, key, source)) = all.iter().find(|c| has(block(c.2, "owned_provinces"), province)) {
        if owner_of(source) == new { return Ok((vec![], format!("{tag} already owns this."))); }
        let country = kid(source, "country").ok_or("This state block names no country.")?;
        match all.iter().find(|c| c.1 == key && owner_of(c.2) == new) {
            // One block per owner: fold this part into the one the country has.
            Some(&(j, _, target)) => {
                let list = block(target, "owned_provinces").ok_or("The new owner's province list is not a block.")?;
                let moved = block(source, "owned_provinces").map_or_else(Vec::new, values);
                edits.entry(j).or_default().extend(with(&history[j].text, list, &moved));
                edits.entry(i).or_default().push((pops::lines(&history[i].text, &(source.start..source.end)), String::new()));
            }
            None => edits.entry(i).or_default().push((country.value_at.clone(), new)),
        }
        let old = owner_of(source).trim_start_matches("c:");
        let mut files = writes(&history, edits, game, mod_root)?;
        for dir in [POPS, BUILDINGS] { files.extend(move_all(game, mod_root, dir, (key, old), (key, tag))?); }
        files.extend(move_forces(game, mod_root, (key, old), (key, tag))?);
        return Ok((files, format!("{key} given to {tag}, with pops, buildings and units.")));
    }
    // Unowned land: everything in the state that no block claims.
    let region_docs = entity::docs(game, mod_root, REGIONS);
    let regions = regions_of(&region_docs);
    let (_, region) = regions.get(state).ok_or("This state has no definition.")?;
    let owned: HashSet<String> = all.iter().filter_map(|c| block(c.2, "owned_provinces")).flat_map(values).map(|v| v.to_uppercase()).collect();
    let free: Vec<String> = block(region, "provinces").map_or_else(Vec::new, values).into_iter().filter(|p| !owned.contains(&p.to_uppercase())).collect();
    if free.is_empty() { return Err("No unowned land here. Wait for the map to update.".into()); }
    let lines = create_lines(&new, &free, None);
    if let Some((i, _, s)) = state_blocks(&history).into_iter().filter(|s| s.1 == state).last() {
        edits.entry(i).or_default().push(pops::insert(&history[i].text, s.close, &lines));
        return Ok((writes(&history, edits, game, mod_root)?, format!("{state} given to {tag}.")));
    }
    let path = mod_root.join(NEW_HISTORY);
    let text = if path.exists() { pops::read(&path)? } else { "STATES = {\n}\n".into() };
    let close = text.rfind('}').ok_or("The new states file has no closing brace.")?;
    let mut wrapped = vec![format!("s:{state} = {{")];
    wrapped.extend(lines.iter().map(|l| format!("\t{l}")));
    wrapped.push("}".to_owned());
    let text = pops::apply(&text, vec![pops::insert(&text, close, &wrapped)]);
    Ok((vec![Write { path, text }], format!("{state} given to {tag}.")))
}

/// Moves a province into the state `to`, keeping its owner.
pub fn province(game: &Path, mod_root: &Path, province: &str, to: &str) -> Result<Change, String> {
    let region_docs = entity::docs(game, mod_root, REGIONS);
    let regions = regions_of(&region_docs);
    let &(new_doc, new) = regions.get(to).ok_or("The selected state has no definition.")?;
    let old = regions.iter().find(|r| has(block(r.1 .1, "provinces"), province));
    if is_sea(&region_docs[new_doc]) || old.is_some_and(|o| is_sea(&region_docs[o.1 .0])) { return Err("Sea provinces cannot be moved.".into()); }
    if old.is_some_and(|o| *o.0 == to) { return Ok((vec![], format!("Already part of {to}."))); }

    let moved = [province.to_owned()];
    let mut note = format!("{province} moved to {to}.");
    let mut edits = Edits::new();
    let (mut prime, mut impassable) = (false, false);
    if let Some((_, &(i, region))) = old {
        let text = &region_docs[i].text;
        let list = block(region, "provinces").ok_or("The old state has no province list.")?;
        if list.kids.len() <= 1 { return Err("A state cannot lose its last province.".into()); }
        let out = edits.entry(i).or_default();
        out.extend(without(text, list, province));
        for (key, was) in [("prime_land", &mut prime), ("impassable", &mut impassable)] {
            if let Some(l) = block(region, key) {
                *was = has(Some(l), province);
                if *was { out.extend(without(text, l, province)); }
            }
        }
        // A city, farm or mine must stay inside its state.
        let barred = block(region, "impassable");
        let spare = values(list).into_iter().find(|v| !v.eq_ignore_ascii_case(province) && !has(barred, v));
        for hub in region.kids.iter().filter(|k| matches!(k.key.as_str(), "city" | "port" | "farm" | "mine" | "wood") && k.value.eq_ignore_ascii_case(province)) {
            if hub.key == "port" {
                out.push((pops::lines(text, &(hub.start..hub.end)), String::new()));
                note += " Old state lost its port.";
            } else if let Some(s) = &spare {
                let quoted = text[hub.value_at.clone()].starts_with('"');
                out.push((hub.value_at.clone(), if quoted { format!("\"{s}\"") } else { s.clone() }));
                note += &format!(" Old state's {} now {s}.", hub.key);
            }
        }
    }
    let text = &region_docs[new_doc].text;
    let list = block(new, "provinces").ok_or("The selected state has no province list.")?;
    let out = edits.entry(new_doc).or_default();
    let first = [format!("\"{province}\"")];
    out.extend(with(text, list, if list.kids.is_empty() { &first } else { &moved }));
    for (key, was) in [("prime_land", prime), ("impassable", impassable)] {
        if !was { continue; }
        match block(new, key) {
            Some(l) => out.extend(with(text, l, &moved)),
            None => out.push(pops::insert(text, new.close, &[format!("{key} = {{ \"{province}\" }}")])),
        }
    }
    let mut files = writes(&region_docs, edits, game, mod_root)?;

    let history = entity::docs(game, mod_root, HISTORY);
    let all = creates(&history);
    let mut edits = Edits::new();
    if let Some(&(i, from, source)) = all.iter().find(|c| has(block(c.2, "owned_provinces"), province)) {
        if from != to {
            let owner = owner_of(source);
            let list = block(source, "owned_provinces").ok_or("The owner's province list is not a block.")?;
            let text = &history[i].text;
            if list.kids.len() <= 1 { edits.entry(i).or_default().push((pops::lines(text, &(source.start..source.end)), String::new())); }
            else { edits.entry(i).or_default().extend(without(text, list, province)); }
            if let Some(&(j, _, target)) = all.iter().find(|c| c.1 == to && owner_of(c.2) == owner) {
                let list = block(target, "owned_provinces").ok_or("The state's province list is not a block.")?;
                edits.entry(j).or_default().extend(with(&history[j].text, list, &moved));
            } else {
                let lines = create_lines(owner, &moved, kid(source, "state_type").map(|k| k.value.as_str()));
                if let Some((j, _, s)) = state_blocks(&history).into_iter().filter(|s| s.1 == to).last() {
                    edits.entry(j).or_default().push(pops::insert(&history[j].text, s.close, &lines));
                } else {
                    let top = history[i].nodes.iter().find(|n| n.key == "STATES" && n.block).ok_or("No STATES block to add to.")?;
                    let mut wrapped = vec![format!("s:{to} = {{")];
                    wrapped.extend(lines.iter().map(|l| format!("\t{l}")));
                    wrapped.push("}".to_owned());
                    edits.entry(i).or_default().push(pops::insert(text, top.close, &wrapped));
                }
            }
        }
    }
    files.extend(writes(&history, edits, game, mod_root)?);
    if let Some(&(_, from, source)) = all.iter().find(|c| has(block(c.2, "owned_provinces"), province)) {
        if from != to {
            let tag = owner_of(source).trim_start_matches("c:");
            let parts = block(source, "owned_provinces").map_or(1, |l| l.kids.len() as u64);
            if parts <= 1 {
                // Nothing of this owner stays behind.
                for dir in [POPS, BUILDINGS] { files.extend(move_all(game, mod_root, dir, (from, tag), (to, tag))?); }
                files.extend(move_forces(game, mod_root, (from, tag), (to, tag))?);
                note += " Its pops, buildings and units went along.";
            } else {
                files.extend(share_pops(game, mod_root, (from, tag), (to, tag), parts)?);
                note += " It took its share of pops.";
            }
        }
    }
    Ok((files, note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn moves_provinces_and_owners() {
        let root = std::env::temp_dir().join("se_transfer_test");
        let _ = fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        let put = |file: &str, text: &str| { let p = game.join(file); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); };
        put("map_data/state_regions/a.txt", "STATE_A = {\n\tprovinces = { \"x000001\" \"x000002\" }\n\tcity = \"x000001\"\n}\nSTATE_B = {\n\tprovinces = { \"x000003\" }\n}\n");
        put("common/history/states/00_states.txt", "STATES = {\n\ts:STATE_A = {\n\t\tcreate_state = {\n\t\t\tcountry = c:AAA\n\t\t\towned_provinces = { x000001 x000002 }\n\t\t}\n\t}\n\ts:STATE_B = {\n\t\tcreate_state = {\n\t\t\tcountry = c:BBB\n\t\t\towned_provinces = { x000003 }\n\t\t}\n\t}\n}\n");

        put("common/history/pops/p.txt", "POPS = {\n\ts:STATE_A = {\n\t\tregion_state:AAA = {\n\t\t\tcreate_pop = {\n\t\t\t\tculture = c\n\t\t\t\tsize = 100\n\t\t\t}\n\t\t}\n\t}\n}\n");
        put("common/history/buildings/b.txt", "BUILDINGS = {\n\ts:STATE_A = {\n\t\tregion_state:AAA = {\n\t\t\tcreate_building = { add_ownership = { country = { country = \"c:AAA\" levels = 1 } } }\n\t\t}\n\t}\n}\n");

        put("common/history/military_formations/f.txt", "MILITARY_FORMATIONS = {\n\tc:AAA ?= {\n\t\tcreate_military_formation = {\n\t\t\ttype = army\n\t\t\tcombat_unit = {\n\t\t\t\tstate_region = s:STATE_A\n\t\t\t\tcount = 2\n\t\t\t}\n\t\t}\n\t}\n}\n");
        let w = move_forces(&game, &ours, ("STATE_A", "AAA"), ("STATE_A", "ZZZ")).unwrap();
        assert!(w[0].text.contains("c:ZZZ ?= {") && w[0].text.matches("create_military_formation").count() == 1, "{}", w[0].text);
        fs::remove_file(game.join("common/history/military_formations/f.txt")).unwrap();

        let (w, _) = province(&game, &ours, "x000001", "STATE_B").unwrap();
        assert_eq!(w.len(), 3);
        assert!(w[0].text.contains("provinces = { \"x000002\" }") && w[0].text.contains("\"x000003\" \"x000001\""), "{}", w[0].text);
        assert!(w[0].text.contains("city = \"x000002\""));
        assert!(w[1].text.contains("owned_provinces = { x000002 }"), "{}", w[1].text);
        assert!(w[1].text.matches("country = c:AAA").count() == 2 && w[1].text.contains("owned_provinces = { x000001 }"), "{}", w[1].text);

        let (w, _) = owner(&game, &ours, "STATE_A", "x000002", "BBB").unwrap();
        assert_eq!(w[0].path, ours.join("common/history/states/00_states.txt"));
        assert!(w[0].text.contains("country = c:BBB\n\t\t\towned_provinces = { x000001 x000002 }"), "{}", w[0].text);

        let (w, _) = split(&game, &ours, "STATE_A", "x000002", "BBB").unwrap();
        assert_eq!(w.len(), 2);
        assert!(w[0].text.contains("country = c:BBB\n\t\t\towned_provinces = { x000002 }"), "{}", w[0].text);
        assert!(w[1].text.matches("size = 50").count() == 2 && w[1].text.contains("region_state:BBB"), "{}", w[1].text);

        let (w, _) = owner(&game, &ours, "STATE_A", "x000001", "CCC").unwrap();
        assert!(w.iter().any(|f| f.text.contains("region_state:CCC") && f.text.contains("country = \"c:CCC\"")));
    }
}
