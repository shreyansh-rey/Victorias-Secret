//! A plain command shell in the mod folder. Line based: full-screen programs do not work in it.
use eframe::egui::{self, RichText};
use std::{io::{BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, process::{Child, ChildStdin, Command, Stdio}, sync::mpsc, thread};

const MARK: &str = "__CWD__";

struct Shell { child: Child, stdin: ChildStdin, rx: mpsc::Receiver<String> }
impl Drop for Shell { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

#[derive(Default)]
pub struct Terminal { shell: Option<Shell>, root: PathBuf, cwd: String, lines: Vec<String>, pub(crate) input: String, focus: bool }

fn pipe(from: impl Read + Send + 'static, to: mpsc::Sender<String>, ctx: egui::Context) {
    thread::spawn(move || {
        let mut reader = BufReader::new(from);
        let mut bytes = vec![];
        while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
            if to.send(String::from_utf8_lossy(&bytes).trim_end().to_owned()).is_err() { return; }
            ctx.request_repaint();
            bytes.clear();
        }
    });
}

fn spawn(root: &Path, ctx: &egui::Context) -> std::io::Result<Shell> {
    let mut cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd = Command::new("powershell");
        cmd.args(["-NoLogo", "-NoProfile", "-NoExit", "-ExecutionPolicy", "Bypass", "-Command", "-"]).creation_flags(0x0800_0000); // no console window
    }
    #[cfg(not(windows))]
    { cmd = Command::new("sh"); }
    let mut child = cmd.current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (tx, rx) = mpsc::channel();
    pipe(child.stdout.take().expect("piped"), tx.clone(), ctx.clone());
    pipe(child.stderr.take().expect("piped"), tx, ctx.clone());
    let mut stdin = child.stdin.take().expect("piped");
    #[cfg(windows)]
    writeln!(stdin, "[Console]::OutputEncoding = [Text.Encoding]::UTF8")?;
    stdin.flush()?;
    Ok(Shell { child, stdin, rx })
}

impl Terminal {
    fn start(&mut self, root: &Path, ctx: &egui::Context) {
        self.root = root.to_owned();
        self.cwd = root.display().to_string();
        self.lines.clear();
        self.shell = spawn(root, ctx).map_err(|e| self.lines.push(format!("Could not start shell: {e}"))).ok();
        self.focus = true;
    }

    fn send(&mut self, command: &str) {
        self.lines.push(format!("PS {}> {command}", self.cwd));
        if matches!(command.trim(), "clear" | "cls") { self.lines.clear(); return; }
        let Some(shell) = &mut self.shell else { return };
        // The second line reports the folder, so the prompt follows `cd`.
        #[cfg(windows)]
        let report = format!("Write-Output \"{MARK}$((Get-Location).Path)\"");
        #[cfg(not(windows))]
        let report = format!("echo \"{MARK}$PWD\"");
        if writeln!(shell.stdin, "{command}\n{report}").and_then(|_| shell.stdin.flush()).is_err() {
            self.lines.push("Shell has closed. Press Restart.".to_owned());
        }
    }

    fn receive(&mut self) {
        let Some(shell) = &self.shell else { return };
        for line in shell.rx.try_iter() {
            match line.split_once(MARK) {
                Some((before, cwd)) => { if !before.is_empty() { self.lines.push(before.to_owned()); } self.cwd = cwd.to_owned(); }
                None => self.lines.push(line),
            }
        }
        if self.lines.len() > 5000 { self.lines.drain(..self.lines.len() - 5000); }
    }

    pub fn restart(&mut self, ctx: &egui::Context) { let root = self.root.clone(); self.start(&root, ctx); }

    /// Output with the prompt as its last line, as in an IDE terminal.
    pub fn show(&mut self, ui: &mut egui::Ui, root: &Path) {
        if self.root != root { self.start(root, ui.ctx()); }
        self.receive();
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        ui.spacing_mut().interact_size.y = height;
        let area = ui.available_rect_before_wrap();
        // A click anywhere in the terminal goes to the input.
        if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.primary_clicked()) { self.focus = true; }
        egui::ScrollArea::both().id_salt("terminal").auto_shrink(false).stick_to_bottom(true)
            .show_rows(ui, height, self.lines.len() + 1, |ui, rows| {
                for row in rows {
                    if let Some(line) = self.lines.get(row) { ui.add(egui::Label::new(RichText::new(line).monospace()).extend()); continue; }
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(format!("PS {}>", self.cwd)).monospace()).extend());
                        let width = (ui.clip_rect().right() - ui.cursor().left() - 8.0).max(260.0);
                        let r = ui.add(egui::TextEdit::singleline(&mut self.input).id_salt("command").font(egui::TextStyle::Monospace)
                            .frame(false).margin(egui::Margin::ZERO).desired_width(width));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            let command = std::mem::take(&mut self.input);
                            self.send(&command);
                            self.focus = true;
                        }
                        if std::mem::take(&mut self.focus) { r.request_focus(); }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn runs_in_folder_and_follows_cd() {
        let root = std::env::temp_dir().join("se_term_test");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let mut t = super::Terminal::default();
        t.start(&root, &eframe::egui::Context::default());
        t.send("cd sub");
        for _ in 0..200 { std::thread::sleep(std::time::Duration::from_millis(10)); t.receive(); if t.cwd.ends_with("sub") { break; } }
        assert!(t.cwd.ends_with("sub"), "{} {:?}", t.cwd, t.lines);
    }
}
