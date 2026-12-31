//! Registry built from the game's script_docs dumps.
use std::collections::HashMap;

#[derive(Default)]
pub struct Entry { pub scopes: Vec<String>, pub targets: Vec<String> }
#[derive(Default)]
pub struct Schema { pub triggers: HashMap<String, Entry>, pub effects: HashMap<String, Entry>, pub links: HashMap<String, Entry> }

fn parse(text: &str, head: &str) -> HashMap<String, Entry> {
    let mut map = HashMap::new();
    let mut name = String::new();
    let list = |s: &str| s.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
    for line in text.lines() {
        if let Some(n) = line.strip_prefix(head) { name = n.trim().to_owned(); map.insert(name.clone(), Entry::default()); continue; }
        let Some(e) = map.get_mut(&name) else { continue };
        let line = line.trim().replace("**", "");
        if let Some(v) = line.strip_prefix("Supported Scopes:").or_else(|| line.strip_prefix("Input Scopes:")) { e.scopes = list(v); }
        if let Some(v) = line.strip_prefix("Supported Targets:").or_else(|| line.strip_prefix("Output Scopes:")) { e.targets = list(v); }
    }
    map
}

pub fn load() -> Schema {
    Schema {
        triggers: parse(&String::from_utf8_lossy(include_bytes!("../assets/script_docs/triggers.log")), "## "),
        effects: parse(&String::from_utf8_lossy(include_bytes!("../assets/script_docs/effects.log")), "## "),
        links: parse(&String::from_utf8_lossy(include_bytes!("../assets/script_docs/event_targets.log")), "### "),
    }
}
