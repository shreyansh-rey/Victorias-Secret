//! Right-click menu of the file trees: copy, paste, rename, delete to Recycle Bin, copy to mod, show in Explorer.
//! Nothing here ever writes inside the game folder.
use crate::theme::Hand;
use eframe::egui::{self, Color32};
use std::{fs, io, path::{Path, PathBuf}};

/// A path that moved (`to` is set) or went to the Recycle Bin, so open tabs can follow.
pub struct Change { pub from: PathBuf, pub to: Option<PathBuf> }

pub enum Action {
    /// Ask for the name of a new item of this kind.
    New(&'static str),
    /// Something was added at this path.
    Added(PathBuf),
}

#[derive(Default)]
pub struct Files { clip: Option<PathBuf>, rename: Option<(PathBuf, String)>, delete: Option<PathBuf> }

fn style(ui: &mut egui::Ui) {
    ui.set_min_width(250.0);
    ui.spacing_mut().button_padding = egui::vec2(14.0, 5.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.visuals_mut().widgets.hovered.weak_bg_fill = Color32::from_rgb(105, 42, 74);
}

fn item(ui: &mut egui::Ui, enabled: bool, text: &str) -> bool {
    let clicked = ui.add_enabled(enabled, egui::Button::new(text)).hand().clicked();
    if clicked { ui.close(); }
    clicked
}

/// `name.txt`, then `name - Copy.txt`, `name - Copy 2.txt`, and so on.
fn free_name(folder: &Path, source: &Path) -> PathBuf {
    let mut to = folder.join(source.file_name().unwrap_or_default());
    let stem = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = source.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    let mut n = 1;
    while to.exists() {
        let number = if n == 1 { String::new() } else { format!(" {n}") };
        to = folder.join(format!("{stem} - Copy{number}{ext}"));
        n += 1;
    }
    to
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() { return fs::copy(from, to).map(drop); }
    fs::create_dir(to)?;
    for e in fs::read_dir(from)? { let e = e?; copy(&e.path(), &to.join(e.file_name()))?; }
    Ok(())
}

fn paste(source: &Path, folder: &Path) -> io::Result<PathBuf> {
    if folder.starts_with(source) { return Err(io::Error::other("a folder cannot go inside itself")); }
    let to = free_name(folder, source);
    copy(source, &to)?;
    Ok(to)
}

/// Copies a game file or folder to the same place in the mod. Files already in the mod are left alone.
/// Returns how many files were copied and how many were left.
fn copy_missing(from: &Path, to: &Path) -> io::Result<(usize, usize)> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
        let mut total = (0, 0);
        for e in fs::read_dir(from)? {
            let e = e?;
            let (copied, left) = copy_missing(&e.path(), &to.join(e.file_name()))?;
            total = (total.0 + copied, total.1 + left);
        }
        return Ok(total);
    }
    if to.exists() { return Ok((0, 1)); }
    if let Some(folder) = to.parent() { fs::create_dir_all(folder)?; }
    fs::copy(from, to)?;
    Ok((1, 0))
}

/// The folder in `to` matching the folder of `path` in `from`, or `to` itself if there is none.
fn counterpart(path: &Path, from: &Path, to: &Path) -> PathBuf {
    let folder = if path.is_dir() { Some(path) } else { path.parent() };
    folder.and_then(|f| f.strip_prefix(from).ok()).map(|rel| to.join(rel)).filter(|p| p.is_dir()).unwrap_or_else(|| to.to_owned())
}

pub(crate) fn reveal(path: &Path) -> io::Result<()> {
    let mut cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd = std::process::Command::new("explorer");
        // Explorer wants the quotes around the path only, not around the whole switch.
        let quoted = format!("\"{}\"", path.display().to_string().replace('/', "\\"));
        cmd.raw_arg(if path.is_dir() { quoted } else { format!("/select,{quoted}") });
    }
    #[cfg(not(windows))]
    { cmd = std::process::Command::new("xdg-open"); cmd.arg(if path.is_dir() { path } else { path.parent().unwrap_or(path) }); }
    cmd.spawn().map(drop)
}

impl Files {
    /// Menu for `path`. `root` is the mod folder and `game` the base game folder, which is read only.
    pub fn menu(&mut self, ui: &mut egui::Ui, path: &Path, root: &Path, game: Option<&Path>, msg: &mut String) -> Option<Action> {
        style(ui);
        let in_game = game.is_some_and(|g| path.starts_with(g));
        // The top folder of either tree stays where it is.
        let mine = path != root && Some(path) != game;
        let mut action = None;
        if in_game {
            if item(ui, mine, "Copy to mod") {
                if let Some(rel) = game.and_then(|g| path.strip_prefix(g).ok()) {
                    let to = root.join(rel);
                    match copy_missing(path, &to) {
                        Ok((0, _)) if !path.is_dir() => *msg = "Already in the mod. Nothing overwritten.".into(),
                        Ok((copied, left)) => {
                            if path.is_dir() { *msg = format!("Copied {copied} files. {left} already in the mod, not overwritten."); }
                            action = Some(Action::Added(to));
                        }
                        Err(e) => *msg = format!("Cannot copy to mod: {e}"),
                    }
                }
            }
            if item(ui, mine, "Copy") { self.clip = Some(path.to_owned()); }
        } else {
            let folder = if path.is_dir() { path } else { path.parent().unwrap_or(root) };
            ui.menu_button("New", |ui| {
                style(ui);
                for (kind, text) in [("txt", "Script file (.txt)"), ("yml", "Localization file (.yml)"), ("folder", "Folder")] {
                    if item(ui, true, text) { action = Some(Action::New(kind)); }
                }
            }).response.hand();
            ui.separator();
            if item(ui, mine, "Copy") { self.clip = Some(path.to_owned()); }
            if item(ui, self.clip.as_ref().is_some_and(|c| c.exists()), "Paste") {
                if let Some(source) = &self.clip {
                    match paste(source, folder) {
                        Ok(to) => action = Some(Action::Added(to)),
                        Err(e) => *msg = format!("Cannot paste: {e}"),
                    }
                }
            }
            ui.separator();
            if item(ui, mine, "Rename...") { self.rename = Some((path.to_owned(), path.file_name().unwrap_or_default().to_string_lossy().into_owned())); }
            if item(ui, mine, "Delete...") { self.delete = Some(path.to_owned()); }
        }
        ui.separator();
        ui.menu_button("Open in", |ui| {
            style(ui);
            let mut target = None;
            if item(ui, true, "Mod base") {
                target = Some(match game { Some(g) if in_game => counterpart(path, g, root), _ => path.to_owned() });
            }
            if item(ui, game.is_some(), "Vic3 base") {
                target = game.map(|g| if in_game { path.to_owned() } else { counterpart(path, root, g) });
            }
            if let Some(t) = target { if let Err(e) = reveal(&t) { *msg = format!("Cannot open Explorer: {e}"); } }
        }).response.hand();
        action
    }

    pub fn dialogs(&mut self, ctx: &egui::Context, msg: &mut String) -> Option<Change> {
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if let Some((from, mut name)) = self.rename.take() {
            let (mut ok, mut cancel) = (false, escape);
            egui::Modal::new("rename".into()).show(ctx, |ui| {
                ui.label("Rename to");
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(360.0));
                ok = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !ok { r.request_focus(); }
                ui.horizontal(|ui| { ok |= ui.button("Rename").hand().clicked(); cancel |= ui.button("Cancel").hand().clicked(); });
            });
            if cancel { return None; }
            let n = name.trim();
            if ok && !n.is_empty() {
                let to = from.with_file_name(n);
                // A change of letter case only is the same file to Windows.
                let same = to.to_string_lossy().eq_ignore_ascii_case(&from.to_string_lossy());
                if n.contains(|c| "<>:\"/\\|?*".contains(c)) { *msg = "Name has a character files cannot use.".into(); }
                else if to.exists() && !same { *msg = "That name is already taken.".into(); }
                else {
                    match fs::rename(&from, &to) {
                        Ok(()) => return Some(Change { from, to: Some(to) }),
                        Err(e) => *msg = format!("Cannot rename: {e}"),
                    }
                }
            }
            self.rename = Some((from, name));
        } else if let Some(path) = self.delete.take() {
            let (mut ok, mut cancel) = (false, escape);
            egui::Modal::new("delete".into()).show(ctx, |ui| {
                ui.label(format!("Move '{}' to the Recycle Bin?", path.file_name().unwrap_or_default().to_string_lossy()));
                ui.label("Unsaved changes in its open tabs are lost.");
                ui.horizontal(|ui| { ok = ui.button("Delete").hand().clicked(); cancel |= ui.button("Cancel").hand().clicked(); });
            });
            if ok {
                match trash::delete(&path) {
                    Ok(()) => return Some(Change { from: path, to: None }),
                    Err(e) => *msg = format!("Cannot delete: {e}"),
                }
            } else if !cancel { self.delete = Some(path); }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paste_never_overwrites() {
        let root = std::env::temp_dir().join("se_paste_test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::fs::write(root.join("d/a.txt"), "1").unwrap();
        super::paste(&root.join("d/a.txt"), &root.join("d")).unwrap();
        super::paste(&root.join("d"), &root).unwrap();
        assert!(root.join("d/a - Copy.txt").is_file() && root.join("d - Copy/a.txt").is_file());
        assert!(super::paste(&root.join("d"), &root.join("d")).is_err());
    }

    #[test]
    fn copy_to_mod_keeps_layout_and_never_overwrites() {
        let root = std::env::temp_dir().join("se_tomod_test");
        let _ = std::fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        std::fs::create_dir_all(game.join("common/laws")).unwrap();
        std::fs::create_dir_all(&ours).unwrap();
        std::fs::write(game.join("common/laws/a.txt"), "game").unwrap();
        std::fs::write(game.join("common/laws/b.txt"), "game").unwrap();
        assert_eq!(super::counterpart(&game.join("common/laws/a.txt"), &game, &ours), ours);
        super::copy_missing(&game.join("common/laws/a.txt"), &ours.join("common/laws/a.txt")).unwrap();
        std::fs::write(ours.join("common/laws/a.txt"), "edited").unwrap();
        assert_eq!(super::copy_missing(&game.join("common"), &ours.join("common")).unwrap(), (1, 1));
        assert_eq!(std::fs::read_to_string(ours.join("common/laws/a.txt")).unwrap(), "edited");
        assert_eq!(super::counterpart(&ours.join("common/laws/a.txt"), &ours, &game), game.join("common/laws"));
    }
}
