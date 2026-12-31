//! Jomini lexer, parser and diagnostics.
use crate::schema::{self, Schema};
use crate::index::{Defs, Index};
use std::path::Path;

pub struct Problem { pub line: usize, pub error: bool, pub text: String }
struct Node { key: String, line: usize, body: Option<Vec<Node>> }
#[derive(Clone, Copy, PartialEq)]
pub enum Ctx { None, Trigger, Effect }

fn add(out: &mut Vec<Problem>, line: usize, error: bool, text: impl Into<String>) { out.push(Problem { line, error, text: text.into() }); }

fn lex(src: &str, out: &mut Vec<Problem>) -> Vec<(String, usize)> {
    let mut t = vec![];
    for (n, line) in src.lines().enumerate() {
        let mut c = line.chars().peekable();
        while let Some(ch) = c.next() {
            let mut s = ch.to_string();
            match ch {
                '#' => break,
                '/' if c.peek() == Some(&'/') => { add(out, n + 1, true, "`//` is not a comment. Use `#`."); break; }
                _ if ch.is_whitespace() => continue,
                '{' | '}' => {}
                '"' => { let mut end = false; for x in c.by_ref() { s.push(x); if x == '"' { end = true; break; } } if !end { add(out, n + 1, true, "Unclosed quote."); } }
                '=' | '<' | '>' | '!' | '?' => { if c.peek() == Some(&'=') { s.push(c.next().unwrap()); } }
                _ => while let Some(&x) = c.peek() { if x.is_whitespace() || "{}=<>!?#\"".contains(x) { break; } s.push(x); c.next(); }
            }
            t.push((s, n + 1));
        }
    }
    t
}

fn is_op(s: &str) -> bool { matches!(s, "=" | "?=" | "!=" | "<" | "<=" | ">" | ">=") }

fn parse(t: &[(String, usize)], i: &mut usize, depth: usize, out: &mut Vec<Problem>) -> Vec<Node> {
    let mut nodes = vec![];
    while *i < t.len() {
        let (s, line) = (t[*i].0.clone(), t[*i].1);
        *i += 1;
        if s == "}" { if depth > 0 { return nodes; } add(out, line, true, "Extra `}`."); continue; }
        if depth > 100 { add(out, line, true, "Nesting too deep."); *i = t.len(); return nodes; }
        let mut node = Node { key: s, line, body: None };
        if node.key == "{" { node.body = Some(parse(t, i, depth + 1, out)); }
        else if t.get(*i).is_some_and(|x| is_op(&x.0)) {
            *i += 1;
            // `rgb {` and `hsv {` put a word before the block.
            if t.get(*i).is_some_and(|x| matches!(x.0.as_str(), "rgb" | "hsv" | "hsv360")) { *i += 1; }
            match t.get(*i) {
                Some((v, _)) if v == "{" => { *i += 1; node.body = Some(parse(t, i, depth + 1, out)); }
                Some((v, _)) if v != "}" => *i += 1,
                _ => add(out, line, true, format!("`{}` has no value.", node.key)),
            }
        }
        nodes.push(node);
    }
    if depth > 0 { add(out, t.last().map_or(1, |x| x.1), true, "Missing `}`."); }
    nodes
}

fn prefix_scope(p: &str) -> Option<&'static str> {
    Some(match p { "c" => "country", "s" => "state_region", "cu" => "culture", "ig" => "interest_group", "je" => "journal_entry", _ => return None })
}

/// Follows a dot chain. `None` means scope unknown, so nothing gets flagged.
fn walk(s: &Schema, key: &str, mut scope: Option<String>, line: usize, out: &mut Vec<Problem>) -> Option<String> {
    for part in key.split('.') {
        if let Some((p, _)) = part.split_once(':') { scope = prefix_scope(p).map(String::from); continue; }
        let Some(e) = s.links.get(part) else { return None };
        if let Some(now) = &scope { if !e.scopes.is_empty() && !e.scopes.iter().any(|x| x == now || x == "none") { add(out, line, false, format!("`{part}` not valid from {now} scope.")); } }
        scope = if e.targets.len() == 1 { Some(e.targets[0].clone()) } else { None };
    }
    scope
}

fn check(s: &Schema, nodes: &[Node], ctx: Ctx, scope: &Option<String>, parent: &str, out: &mut Vec<Problem>) {
    for n in nodes {
        let k = n.key.as_str();
        let fix = match (k, parent) {
            ("is_at_war_with", _) => Some("has_war_with"),
            ("double_sided_gold" | "double_sided_bad", _) => Some("progress_texture / background_texture"),
            ("should_be_pinned_by_default", _) => Some("should_be_pinned_by_default_uninvolved_or_context"),
            ("base", "ai_chance") => Some("value"),
            ("war_goal", "add_war_goal") => Some("type"),
            _ => None,
        };
        if let Some(f) = fix { add(out, n.line, true, format!("`{k}` is wrong. Use `{f}`.")); }
        let switch = match k {
            "trigger" | "limit" | "visible" | "possible" | "complete" | "fail" | "is_visible" | "can_enact" => Some(Ctx::Trigger),
            "effect" | "immediate" | "on_activate" | "on_timeout" | "option" | "on_weekly_pulse" | "on_monthly_pulse" => Some(Ctx::Effect),
            _ => None,
        };
        if let (Some(c), Some(b)) = (switch, &n.body) { check(s, b, c, scope, k, out); continue; }
        let (mine, other, name, wrong) = match ctx {
            Ctx::Trigger => (&s.triggers, &s.effects, "trigger", "effect"),
            Ctx::Effect => (&s.effects, &s.triggers, "effect", "trigger"),
            Ctx::None => { if let Some(b) = &n.body { check(s, b, ctx, scope, k, out); } continue; }
        };
        let entry = mine.get(k);
        if let Some(e) = entry {
            if let Some(now) = scope { if !e.scopes.is_empty() && !e.scopes.iter().any(|x| x == now || x == "none") { add(out, n.line, false, format!("`{k}` not supported in {now} scope."));  } }
        } else if other.contains_key(k) && !matches!(k, "if" | "else_if" | "else") {
            add(out, n.line, true, format!("`{k}` is {wrong}, used in {name} block."));
        }
        let Some(b) = &n.body else { continue };
        let flow = matches!(k, "if" | "else_if" | "else" | "while" | "hidden_effect" | "hidden_trigger" | "show_as_tooltip" | "AND" | "OR" | "NOT" | "NOR" | "NAND" | "calc_true_if" | "trigger_if" | "trigger_else_if" | "trigger_else");
        // A top-level block is a definition: its body keeps the file's context.
        if flow || parent.is_empty() { check(s, b, ctx, scope, k, out); }
        else if ["any_", "every_", "random_", "ordered_"].iter().any(|p| k.starts_with(p)) && k != "random_list" {
            let next = entry.filter(|e| e.targets.len() == 1).map(|e| e.targets[0].clone());
            check(s, b, ctx, &next, k, out);
        } else if k.contains(':') || k.contains('.') || s.links.contains_key(k) {
            let next = walk(s, k, scope.clone(), n.line, out);
            check(s, b, ctx, &next, k, out);
        } else { check(s, b, Ctx::None, scope, k, out); }
    }
}


pub fn diagnose(s: &Schema, path: &Path, text: &str, bom: bool) -> Vec<Problem> {
    let mut out = vec![];
    let p = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let (txt, yml) = (p.ends_with(".txt"), p.ends_with(".yml"));
    if !(txt || yml) { return out; }
    if !bom { add(&mut out, 1, true, "File lacks UTF-8 BOM."); }
    if p.contains("/common/events/") || p.contains("/common/localization/") { add(&mut out, 1, true, "events/ and localization/ must not be inside common/."); }
    if yml {
        if p.contains("_l_english") && text.lines().next().map(str::trim_end) != Some("l_english:") { add(&mut out, 1, true, "Line 1 must be `l_english:`."); }
        return out;
    }
    let tokens = lex(text, &mut out);
    let nodes = parse(&tokens, &mut 0, 0, &mut out);
    let ctx = if p.contains("/scripted_triggers/") { Ctx::Trigger } else if p.contains("/scripted_effects/") { Ctx::Effect } else { Ctx::None };
    let before = out.len();
    check(s, &nodes, ctx, &None, "", &mut out);
    // `base` in ai_chance is only wrong for scripted buttons.
    if !p.contains("/scripted_buttons/") { let mut i = 0; out.retain(|x| { i += 1; i <= before || !x.text.starts_with("`base`") }); }
    out.sort_by_key(|x| x.line);
    out
}

/// Cross-file checks: prefixed references and localization keys.
fn refs(d: &Defs, path: &Path, text: &str, out: &mut Vec<Problem>) {
    if !path.extension().is_some_and(|e| e == "txt") { return; }
    let events = path.components().any(|c| c.as_os_str() == "events");
    let tokens = lex(text, &mut vec![]);
    for (i, (word, line)) in tokens.iter().enumerate() {
        for part in word.split('.') {
            let Some((kind, name)) = part.split_once(':') else { continue };
            // An empty set means that folder was not found, so stay quiet.
            if let Some(set) = d.get(kind).filter(|s| !s.is_empty()) { if !set.contains(name) && !name.contains('$') { add(out, *line, false, format!("Unknown reference `{part}`.")); } }
        }
        let loc_key = word == "custom_tooltip" || (events && matches!(word.as_str(), "title" | "desc" | "flavor" | "name"));
        if !loc_key || tokens.get(i + 1).is_none_or(|t| t.0 != "=") { continue; }
        let Some((v, line)) = tokens.get(i + 2) else { continue };
        if v != "{" && !v.contains([':', '$', '"']) && d.get("loc").is_some_and(|s| !s.is_empty() && !s.contains(v)) { add(out, *line, false, format!("Missing localization `{v}`.")); }
    }
    out.sort_by_key(|p| p.line);
}

/// Scope after a dot chain such as `c:GBR.capital`.
pub fn chain_scope(s: &Schema, chain: &str, scope: Option<String>) -> Option<String> { walk(s, chain, scope, 0, &mut vec![]) }

/// Block context and scope at the end of `head`. Mirrors the rules in `check`.
pub fn context(s: &Schema, path: &Path, head: &str) -> (Ctx, Option<String>) {
    let p = path.to_string_lossy().replace('\\', "/");
    let base = if p.contains("/scripted_triggers/") { Ctx::Trigger } else if p.contains("/scripted_effects/") { Ctx::Effect } else { Ctx::None };
    let tokens = lex(head, &mut vec![]);
    let mut stack = vec![(base, None::<String>)];
    for (i, (t, _)) in tokens.iter().enumerate() {
        if t == "}" { if stack.len() > 1 { stack.pop(); } continue; }
        if t != "{" { continue; }
        let (ctx, scope) = stack.last().cloned().unwrap_or((base, None));
        let k = if i >= 2 && is_op(&tokens[i - 1].0) { tokens[i - 2].0.as_str() } else { "" };
        let next = match k {
            "trigger" | "limit" | "visible" | "possible" | "complete" | "fail" | "is_visible" | "can_enact" => (Ctx::Trigger, scope),
            "effect" | "immediate" | "on_activate" | "on_timeout" | "option" | "on_weekly_pulse" | "on_monthly_pulse" => (Ctx::Effect, scope),
            "" | "if" | "else_if" | "else" | "while" | "hidden_effect" | "hidden_trigger" | "show_as_tooltip" | "AND" | "OR" | "NOT" | "NOR" | "NAND" | "calc_true_if" | "trigger_if" | "trigger_else_if" | "trigger_else" => (ctx, scope),
            _ if ["any_", "every_", "random_", "ordered_"].iter().any(|p| k.starts_with(p)) && k != "random_list" => {
                let e = if ctx == Ctx::Trigger { s.triggers.get(k) } else { s.effects.get(k) };
                (ctx, e.filter(|e| e.targets.len() == 1).map(|e| e.targets[0].clone()))
            }
            _ if stack.len() == 1 => (ctx, scope),
            _ if k.contains([':', '.']) || s.links.contains_key(k) => (ctx, chain_scope(s, k, scope)),
            // Parameter block in script; in database files the outer context carries on.
            _ => (if ctx == Ctx::None { ctx } else { Ctx::None }, scope),
        };
        stack.push(next);
    }
    stack.pop().unwrap_or((base, None))
}

#[derive(Default)]
pub struct Panel { schema: Option<Schema>, key: (std::path::PathBuf, String), list: Vec<Problem>, version: u32 }
impl Panel {
    pub fn schema(&mut self) -> &Schema { self.schema.get_or_insert_with(schema::load) }
    pub fn update(&mut self, path: &Path, text: &str, bom: bool, index: &Index) {
        if self.key.0 != path || self.key.1 != text || self.version != index.version {
            self.version = index.version;
            let s = self.schema.get_or_insert_with(schema::load);
            self.list = diagnose(s, path, text, bom);
            if let Some(d) = &index.defs { refs(d, path, text, &mut self.list); }
            self.key = (path.to_owned(), text.to_owned());
        }
    }
    /// Problems of this file; empty for any other.
    pub fn problems(&self, path: Option<&Path>) -> &[Problem] {
        if path == Some(self.key.0.as_path()) { &self.list } else { &[] }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn catches() {
        let s = crate::schema::load();
        assert!(s.triggers.len() > 100 && s.effects.len() > 100 && s.links.len() > 50);
        let src = "e.1 = {\n trigger = { is_at_war_with = c:GBR add_treasury = 5 }\n // x\n immediate = { c:GBR = { every_scope_state = { limit = { is_incorporated = yes } } } }\n";
        for p in super::diagnose(&s, std::path::Path::new("m/events/a.txt"), src, true) { println!("{} {}", p.line, p.text); }
    }
}
