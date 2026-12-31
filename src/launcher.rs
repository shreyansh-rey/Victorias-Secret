//! Mods, playsets (launcher-v2.sqlite), content_load.json and game launch.
use rusqlite::{params, Connection, OpenFlags, Result};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::Command, time::{SystemTime, UNIX_EPOCH}};

pub struct Mod { pub id: String, pub name: String, pub path: PathBuf }
pub struct Playset { pub id: String, pub name: String, pub active: bool }

pub fn base() -> PathBuf {
    dirs::document_dir().unwrap_or_default().join("Paradox Interactive").join("Victoria 3")
}

fn meta(root: &Path) -> Option<Value> {
    let s = fs::read_to_string(root.join(".metadata").join("metadata.json")).ok()?;
    serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()
}

/// Every subfolder of mod/ that holds .metadata/metadata.json.
pub fn scan() -> Vec<Mod> {
    let mut mods: Vec<Mod> = fs::read_dir(base().join("mod")).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.join(".metadata/metadata.json").is_file())
        .map(|path| {
            let folder = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = meta(&path).and_then(|m| m["name"].as_str().map(str::to_owned)).unwrap_or(folder);
            Mod { id: String::new(), name, path }
        }).collect();
    mods.sort_by_key(|m| m.name.to_lowercase());
    mods
}

/// Opens existing database only. The Paradox launcher owns its schema.
fn db() -> Result<Connection> {
    let c = Connection::open_with_flags(base().join("launcher-v2.sqlite"), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.busy_timeout(std::time::Duration::from_secs(3))?;
    Ok(c)
}

fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

/// Adds or updates found mods, fills in their database ids.
pub fn sync(mods: &mut [Mod]) -> Result<()> {
    let file = base().join("launcher-v2.sqlite");
    let backup = base().join("launcher-v2.sqlite.backup");
    if file.is_file() && !backup.exists() {
        fs::copy(&file, &backup).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    }
    let mut c = db()?;
    let tx = c.transaction()?;
    for m in mods {
        let dir = m.path.to_string_lossy().into_owned();
        let data = meta(&m.path).unwrap_or(Value::Null);
        let tags = if data["tags"].is_array() { data["tags"].to_string() } else { "[]".into() };
        let found: Option<String> = tx.query_row("SELECT id FROM mods WHERE dirPath = ?1 COLLATE NOCASE", [&dir], |r| r.get(0))
            .map(Some).or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })?;
        let game = data["supported_game_version"].as_str().unwrap_or("");
        if let Some(id) = found {
            tx.execute("UPDATE mods SET displayName=?2, tags=?3, requiredVersion=?4, status='ready_to_play' WHERE id=?1",
                params![id, m.name, tags, game])?;
            m.id = id;
        } else {
            m.id = uuid::Uuid::new_v4().to_string();
            let folder = m.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            tx.execute("INSERT INTO mods (id,name,displayName,tags,requiredVersion,dirPath,status,source,timeUpdated,metadataId,metadataVersion,metadataStatus)
                VALUES (?1,?2,?3,?4,?5,?6,'ready_to_play','local',?7,?8,?9,'applied')",
                params![m.id, folder, m.name, tags, game, dir, now_ms() / 1000, data["id"].as_str(), data["version"].as_str()])?;
        }
    }
    tx.commit()
}

pub fn playsets() -> Result<Vec<Playset>> {
    let c = db()?;
    let mut q = c.prepare("SELECT id, name, IFNULL(isActive,0) FROM playsets WHERE isRemoved=0 ORDER BY createdOn")?;
    let rows = q.query_map([], |r| Ok(Playset { id: r.get(0)?, name: r.get(1)?, active: r.get(2)? }))?;
    rows.collect()
}

pub fn create(name: &str, mod_ids: &[String]) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let mut c = db()?;
    let tx = c.transaction()?;
    tx.execute("INSERT INTO playsets (id,name,isActive,loadOrder,createdOn,updatedOn) VALUES (?1,?2,0,'custom',?3,?3)", params![id, name, now_ms()])?;
    for (position, m) in mod_ids.iter().enumerate() {
        tx.execute("INSERT INTO playsets_mods (playsetId,modId,enabled,position) VALUES (?1,?2,1,?3)", params![id, m, position as i64])?;
    }
    tx.commit()?;
    Ok(id)
}

/// Marks playset active and writes its mods to content_load.json.
pub fn activate(id: &str) -> std::result::Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    let mut c = db().map_err(err)?;
    let tx = c.transaction().map_err(err)?;
    tx.execute("UPDATE playsets SET isActive = (id = ?1)", [id]).map_err(err)?;
    let paths: Vec<String> = {
        let mut q = tx.prepare("SELECT m.dirPath FROM playsets_mods p JOIN mods m ON m.id=p.modId
            WHERE p.playsetId=?1 AND p.enabled=1 AND m.dirPath IS NOT NULL ORDER BY p.position").map_err(err)?;
        let rows = q.query_map([id], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<_>>().map_err(err)?
    };
    let file = base().join("content_load.json");
    let mut data = match fs::read_to_string(&file) {
        Ok(s) => serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).map_err(|e| format!("content_load.json is broken: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({ "disabledDLC": [], "enabledUGC": [] }),
        Err(e) => return Err(e.to_string()),
    };
    if !data.is_object() { return Err("content_load.json is not an object.".into()); }
    data["enabledMods"] = paths.iter().map(|p| json!({ "path": p })).collect();
    fs::write(&file, format!("{data:#}")).map_err(|e| e.to_string())?;
    tx.commit().map_err(err)
}

pub fn steam_roots() -> Vec<PathBuf> {
    let mut roots = vec![];
    // Steam records its own folder in the registry.
    let mut reg = Command::new("reg");
    reg.args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"]);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut reg, 0x0800_0000); // no console window
    if let Ok(out) = reg.output() {
        if let Some((_, p)) = String::from_utf8_lossy(&out.stdout).split_once("REG_SZ") { roots.push(PathBuf::from(p.trim())); }
    }
    for drive in 'C'..='Z' {
        for dir in [r"Program Files (x86)\Steam", r"Program Files\Steam", "SteamLibrary", "Steam"] {
            roots.push(PathBuf::from(format!(r"{drive}:\{dir}")));
        }
    }
    // Extra library folders, on any drive.
    for root in roots.clone() {
        let vdf = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
        for line in vdf.lines() {
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() > 3 && parts[1] == "path" { roots.push(PathBuf::from(parts[3].replace(r"\\", r"\"))); }
        }
    }
    roots
}

pub fn launch(exe: &Path) -> std::io::Result<()> {
    Command::new(exe).current_dir(exe.parent().unwrap_or(Path::new("."))).spawn().map(|_| ())
}
