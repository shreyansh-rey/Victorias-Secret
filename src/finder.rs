//! Finds the Victoria 3 root folder (the one holding game/ and binaries/) and shows the splash meanwhile.
use crate::{launcher, theme, theme::Hand};
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use std::{fs, path::{Path, PathBuf}, sync::mpsc, collections::VecDeque};

fn settings() -> PathBuf { PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("VictoriasSecret").join("game.txt") }
fn valid(root: &Path) -> bool { root.join("game/map_data/provinces.png").is_file() }

fn search() -> Option<PathBuf> {
    // Usual Steam places first, then every drive, shallow folders first.
    if let Some(p) = launcher::steam_roots().into_iter().map(|r| r.join("steamapps/common/Victoria 3")).find(|p| valid(p)) { return Some(p); }
    let mut queue: VecDeque<(PathBuf, u8)> = ('C'..='Z').map(|d| (PathBuf::from(format!("{d}:\\")), 0)).collect();
    while let Some((dir, depth)) = queue.pop_front() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) { continue; } // links are skipped, so no loops
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "game" && valid(&dir) { return Some(dir); }
            if name.starts_with('$') || name == "windows" || name == "node_modules" || depth >= 9 { continue; }
            queue.push_back((e.path(), depth + 1));
        }
    }
    None
}

pub struct Finder { pub root: Option<PathBuf>, task: Option<mpsc::Receiver<Option<PathBuf>>>, blur: Option<egui::TextureHandle>, frames: u32, note: &'static str }

impl Finder {
    pub fn start() -> Self {
        let saved = fs::read_to_string(settings()).ok().map(|s| PathBuf::from(s.trim())).filter(|p| valid(p));
        let task = saved.is_none().then(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(search()); });
            rx
        });
        Self { root: saved, task, blur: None, frames: 0, note: "" }
    }
    fn keep(&mut self, root: PathBuf) {
        let file = settings();
        if let Some(d) = file.parent() { let _ = fs::create_dir_all(d); }
        if fs::write(file, root.to_string_lossy().as_bytes()).is_err() { eprintln!("Cannot remember game folder"); }
        self.root = Some(root);
        self.task = None;
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.task.as_ref().and_then(|r| r.try_recv().ok()) {
            self.task = None;
            if let Some(p) = result { self.keep(p); }
        }
        if self.root.is_some() { return; }
        ctx.request_repaint();
        self.frames += 1;
        // egui has no blur filter: photograph the window, shrink it, and stretch it back.
        if self.frames == 3 { ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default())); }
        let shot = ctx.input(|i| i.events.iter().find_map(|e| match e { egui::Event::Screenshot { image, .. } => Some(image.clone()), _ => None }));
        if let Some(img) = shot {
            const N: usize = 10;
            let [w, h] = img.size;
            let (sw, sh) = (w / N, h / N);
            let pixels = (0..sw * sh).map(|i| {
                let mut sum = [0u32; 3];
                for y in 0..N { for x in 0..N {
                    let p = img.pixels[((i / sw) * N + y) * w + (i % sw) * N + x];
                    sum = [sum[0] + p.r() as u32, sum[1] + p.g() as u32, sum[2] + p.b() as u32];
                } }
                let n = (N * N) as u32;
                Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8)
            }).collect();
            self.blur = Some(ctx.load_texture("blur", egui::ColorImage::new([sw, sh], pixels), egui::TextureOptions::LINEAR));
        }
        if self.frames < 6 { return; }
        let screen = ctx.screen_rect();
        egui::Area::new("finder".into()).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
            ui.allocate_rect(screen, egui::Sense::click_and_drag()); // blocks the app behind
            let p = ui.painter().clone();
            if let Some(t) = &self.blur { p.image(t.id(), screen, egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE); }
            p.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            let c = screen.center() - egui::vec2(0.0, 50.0);
            let searching = self.task.is_some();
            let turn = if searching { ui.input(|i| i.time) as f32 * 3.0 } else { 0.0 };
            p.circle_filled(c, 62.0, Color32::from_rgb(12, 12, 16));
            for r in [54.0_f32, 45.0, 36.0] { p.circle_stroke(c, r, Stroke::new(1.0_f32, theme::HOVER)); }
            for half in [0.0, std::f32::consts::PI] {
                let at = |r: f32| c + Vec2::angled(turn + half) * r;
                p.line_segment([at(27.0), at(59.0)], Stroke::new(5.0_f32, Color32::from_white_alpha(60)));
            }
            p.circle_filled(c, 22.0, theme::ACCENT);
            p.circle_filled(c + Vec2::angled(turn) * 13.0, 3.0, theme::TEXT);
            p.circle_filled(c, 4.0, theme::BG);
            let text = if searching { "Looking for Her Majesty" } else { "Her Majesty was not found. Where is Victoria 3?" };
            p.text(c + egui::vec2(0.0, 105.0), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(26.0), theme::TEXT);
            p.text(c + egui::vec2(0.0, 140.0), egui::Align2::CENTER_CENTER, self.note, egui::FontId::proportional(17.0), theme::ACCENT);
            let button = egui::Rect::from_center_size(c + egui::vec2(0.0, 185.0), egui::vec2(240.0, 40.0));
            if ui.put(button, egui::Button::new("Choose game folder")).hand().clicked() {
                if let Some(mut picked) = rfd::FileDialog::new().set_title("Victoria 3 folder").pick_folder() {
                    // Accept the root, game/ or binaries/.
                    if !valid(&picked) { picked.pop(); }
                    if valid(&picked) { self.keep(picked) } else { self.note = "That folder has no game/map_data/provinces.png" }
                }
            }
        });
    }
}
