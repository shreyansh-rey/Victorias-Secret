//! State map with optional province lines, country ownership and strategic regions.
//! Game files load in a background thread; mod files override game files of the same name.
use crate::{entity::{self, Target}, jump::Kind, theme::{self, Hand}};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::{collections::{BTreeMap, HashMap}, fs, path::{Path, PathBuf}, sync::{mpsc, Arc}};

const TILE: usize = 2048;
const NONE: usize = usize::MAX;
type Tiles = Vec<([usize; 2], ColorImage)>;

struct Region { key: String, name: String, color: Color32, sea: bool, area: usize }
#[derive(Default)]
struct Country { tag: String, name: String, color: [u8; 3], kind: String, cultures: Vec<String> }
/// The part of one state region held by one owner.
struct Cell { region: usize, country: usize, min: [usize; 2], max: [usize; 2] }
struct Data { area_colors: Vec<Color32>, areas: Vec<String>, w: usize, h: usize, rgb: Vec<u8>, at: Vec<u16>, regions: Vec<Region>, countries: Vec<Country>, cells: Vec<Cell>, by_province: HashMap<u32, u16>,
    /// Strategic region keys by index, and those of the water regions.
    area_keys: Vec<String>, water: std::collections::HashSet<String> }

#[derive(Clone, Copy, PartialEq)]
struct Layers { provinces: bool, countries: bool, regions: bool, states: bool }
impl Default for Layers { fn default() -> Self { Self { provinces: false, countries: false, regions: false, states: true } } }

impl Data {
    fn id(&self, i: usize) -> u32 { u32::from_be_bytes([0, self.rgb[i * 3], self.rgb[i * 3 + 1], self.rgb[i * 3 + 2]]) }
    /// What gets hovered and selected: an owner's state, or the whole region without countries.
    fn unit(&self, cell: u16, l: Layers) -> usize {
        match self.cells.get(cell as usize) {
            None => NONE,
            // Without states, a whole country or region is one unit.
            Some(c) if !l.states => match (l.countries, l.regions) { (true, false) => c.country, (false, true) => self.regions[c.region].area, _ => NONE },
            Some(_) if l.countries => cell as usize,
            Some(c) if l.regions => self.regions[c.region].area,
            Some(c) => c.region,
        }
    }
}

pub(crate) fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() { files(&p, ext, out) } else if p.extension().is_some_and(|e| e == ext) { out.push(p) }
    }
}

/// Script files of one folder, split into tokens, with mod files replacing game files of equal name.
fn scripts(roots: [&Path; 2], dir: &str) -> Result<Vec<Vec<String>>, String> {
    // A mod file replaces the game file of the same name; `replace_paths` drops the whole game folder.
    // Game files come first, so whatever the mod says is applied on top.
    let [game, mod_root] = roots;
    let (mut base, mut ours) = (vec![], vec![]);
    if !crate::index::replaced(mod_root).iter().any(|p| p == dir) { files(&game.join(dir), "txt", &mut base); }
    files(&mod_root.join(dir), "txt", &mut ours);
    base.retain(|p| !ours.iter().any(|o| o.file_name() == p.file_name()));
    base.sort();
    ours.sort();
    base.iter().chain(&ours).map(|p| {
        let text = fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let clean = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n")
            .replace('{', " { ").replace('}', " } ").replace('=', " = ").replace('"', " ").replace('\u{feff}', "");
        Ok(clean.split_whitespace().map(str::to_owned).collect())
    }).collect()
}

/// Database folders merge entry by entry: a later entry replaces an earlier one, `INJECT:` adds to it.
pub(crate) fn entries(roots: [&Path; 2], dir: &str) -> Result<Vec<Vec<String>>, String> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    for tokens in scripts(roots, dir)? {
        let mut i = 0;
        while i + 2 < tokens.len() {
            if tokens[i + 1] != "=" || tokens[i + 2] != "{" { i += 1; continue; }
            let (mut end, mut depth) = (i + 2, 0);
            while end < tokens.len() {
                match tokens[end].as_str() { "{" => depth += 1, "}" => depth -= 1, _ => {} }
                if depth == 0 { break; }
                end += 1;
            }
            let (mode, key) = tokens[i].rsplit_once(':').unwrap_or(("", &tokens[i]));
            let inner = &tokens[i + 3..end.min(tokens.len())];
            let old = out.iter().position(|e| e.0 == key).map(|at| out.remove(at).1);
            let mut merged = if mode.contains("INJECT") { old.unwrap_or_default() } else { vec![] };
            merged.extend_from_slice(inner);
            out.push((key.to_owned(), merged));
            i = end + 1;
        }
    }
    Ok(out.into_iter().map(|(key, inner)| [key, "=".into(), "{".into()].into_iter().chain(inner).chain(["}".to_owned()]).collect()).collect())
}
fn province(t: &str) -> Option<u32> { u32::from_str_radix(t.strip_prefix(['x', 'X'])?, 16).ok() }

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let f = |n: f32| { let k = (n + h * 6.0) % 6.0; ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8 };
    [f(5.0), f(3.0), f(1.0)]
}

/// Three numbers of a `color` block as RGB. `space` is the block's name.
pub(crate) fn color_of(space: &str, n: [f32; 3]) -> [u8; 3] {
    match space {
        "hsv" => hsv(n[0], n[1], n[2]),
        "hsv360" => hsv(n[0] / 360.0, n[1] / 100.0, n[2] / 100.0),
        _ if n.iter().all(|v| *v <= 1.0) => n.map(|v| (v * 255.0) as u8),
        _ => n.map(|v| v as u8),
    }
}

/// Calls `visit(path, field, token)` for each value; `path` holds the names of the open blocks.
pub(crate) fn walk<'a>(tokens: &'a [String], mut visit: impl FnMut(&[&'a str], &'a str, &'a str)) {
    let (mut path, mut last, mut field): (Vec<&str>, &str, &str) = (vec![], "", "");
    for t in tokens.iter().map(String::as_str) {
        match t {
            "=" => { field = last; continue; }
            // `color = hsv { .. }` keeps the colour space in the block name.
            "{" => path.push(if last.starts_with("hsv") || last == "rgb" { last } else { field }),
            "}" => { path.pop(); field = ""; }
            _ => { visit(&path, field, t); field = ""; }
        }
        last = t;
    }
}

fn load(game: PathBuf, mod_root: PathBuf) -> Result<Data, String> {
    let game = game.join("game");
    let roots = [game.as_path(), mod_root.as_path()];
    let mut png = mod_root.join("map_data/provinces.png");
    if !png.is_file() { png = game.join("map_data/provinces.png"); }
    let img = image::open(&png).map_err(|e| format!("{}: {e}", png.display()))?.into_rgb8();
    let (w, h) = (img.width() as usize, img.height() as usize);

    let mut state_provinces: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for tokens in entries(roots, "map_data/state_regions")? {
        walk(&tokens, |path, _, t| {
            if let ([key, "provinces"], Some(id)) = (path, province(t)) {
                state_provinces.entry((*key).to_owned()).or_default().push(id);
            }
        });
    }

    // Strategic regions list their states; the .md file there is skipped by extension.
    let mut area_keys: Vec<String> = vec![];
    let mut area_of: HashMap<String, usize> = HashMap::new();
    let mut rgb_of: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut hsv_keys = std::collections::HashSet::new();
    for tokens in entries(roots, "common/strategic_regions")? {
        walk(&tokens, |path, _, t| {
            if let [key, space @ ("map_color" | "rgb" | "hsv" | "hsv360")] = path {
                let i = area_keys.iter().position(|k| k == key).unwrap_or_else(|| { area_keys.push((*key).to_owned()); area_keys.len() - 1 });
                if let Ok(n) = t.trim_end_matches('%').parse::<f32>() { rgb_of.entry(i).or_default().push(if t.ends_with('%') { n / 100.0 } else { n }); }
                if space.starts_with("hsv") { hsv_keys.insert((i, *space == "hsv360")); }
            }
            if let [key, "states"] = path {
                let i = area_keys.iter().position(|k| k == key).unwrap_or_else(|| { area_keys.push((*key).to_owned()); area_keys.len() - 1 });
                area_of.insert(t.to_owned(), i);
            }
        });
    }

    let mut defs: BTreeMap<String, Country> = BTreeMap::new();
    for tokens in entries(roots, "common/country_definitions")? {
        let mut numbers: Vec<f32> = vec![];
        walk(&tokens, |path, field, t| {
            let Some(tag) = path.first().map(|s| s.rsplit(':').next().unwrap_or(s)) else { return };
            let c = defs.entry(tag.into()).or_default();
            match path.get(1).copied() {
                None if field == "country_type" => c.kind = t.into(),
                Some("cultures") => c.cultures.extend(t.split(',').filter(|x| !x.is_empty()).map(str::to_owned)),
                Some(space @ ("color" | "rgb" | "hsv" | "hsv360")) => if let Ok(n) = t.parse() {
                    numbers.push(n);
                    if numbers.len() == 3 {
                        let n = [numbers[0], numbers[1], numbers[2]];
                        c.color = color_of(space, n);
                        numbers.clear();
                    }
                }
                _ => {}
            }
        });
    }

    // Who owns each province at game start.
    let mut owners: HashMap<u32, String> = HashMap::new();
    for tokens in scripts(roots, "common/history/states")? {
        let mut tag = "";
        walk(&tokens, |path, field, t| {
            if field == "country" { if let Some(c) = t.strip_prefix("c:") { tag = c; } }
            if path.last() == Some(&"owned_provinces") { if let Some(id) = province(t) { owners.insert(id, tag.into()); } }
        });
    }

    let mut locs = vec![];
    files(&game.join("localization/english"), "yml", &mut locs);
    files(&mod_root.join("localization"), "yml", &mut locs);
    let mut names: HashMap<String, String> = HashMap::new();
    for text in locs.iter().filter(|p| p.to_string_lossy().ends_with("_l_english.yml")).filter_map(|p| fs::read_to_string(p).ok()) {
        for line in text.lines() {
            let Some((key, rest)) = line.split_once(':') else { continue };
            let key = key.trim();
            if !(state_provinces.contains_key(key) || defs.contains_key(key) || area_keys.iter().any(|a| a == key)) { continue; }
            if let (Some(a), Some(b)) = (rest.find('"'), rest.rfind('"')) {
                if b > a { names.insert(key.into(), rest[a + 1..b].into()); }
            }
        }
    }
    let name = |k: &str| names.get(k).cloned().unwrap_or_else(|| k.to_owned());

    let countries: Vec<Country> = defs.into_iter().map(|(tag, c)| Country { name: name(&tag), tag, ..c }).collect();
    let country_of: HashMap<&str, usize> = countries.iter().enumerate().map(|(i, c)| (c.tag.as_str(), i)).collect();
    let (mut regions, mut cells, mut by_province) = (vec![], Vec::<Cell>::new(), HashMap::new());
    let mut seen = HashMap::new();
    // Oceans are what the sea files define.
    let named_in = |dir: &str, file: &str| -> std::collections::HashSet<String> {
        entity::files(&game, &mod_root, dir).into_iter()
            .filter(|p| p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(file)))
            .filter_map(|p| fs::read_to_string(p).ok())
            .flat_map(|t| entity::parse(t.trim_start_matches('\u{feff}')).into_iter().map(|n| entity::bare(&n.key).to_owned()).collect::<Vec<_>>())
            .collect()
    };
    let seas = named_in("map_data/state_regions", "99_seas");
    let water = named_in("common/strategic_regions", "water_strategic_regions");
    for (r, (key, ids)) in state_provinces.into_iter().enumerate() {
        let n = (r as u32 + 1).wrapping_mul(2654435761);
        // Without a sea file, go by the key.
        let sea = if seas.is_empty() { key.contains("SEA") || key.contains("OCEAN") || key.contains("LAKE") } else { seas.contains(&key) };
        let color = if sea { Color32::from_rgb(38, 62, 98) } else { Color32::from_rgb(70 + (n >> 24) as u8 % 170, 70 + (n >> 16) as u8 % 170, 70 + (n >> 8) as u8 % 170) };
        for id in ids {
            let country = owners.get(&id).and_then(|t| country_of.get(t.as_str())).copied().unwrap_or(NONE);
            let cell = *seen.entry((r, country)).or_insert_with(|| {
                cells.push(Cell { region: r, country, min: [w, h], max: [0, 0] });
                (cells.len() - 1) as u16
            });
            by_province.insert(id, cell);
        }
        let area = area_of.get(&key).copied().unwrap_or(NONE);
        regions.push(Region { name: name(&key), key, color, sea, area });
    }

    let areas = area_keys.iter().map(|k| name(k)).collect();
    let area_colors: Vec<Color32> = (0..area_keys.len()).map(|i| {
        let Some(&[.., a, b, c]) = rgb_of.get(&i).map(Vec::as_slice) else { return Color32::WHITE };
        let [r, g, b] = if hsv_keys.contains(&(i, true)) { hsv(a / 360.0, b / 100.0, c / 100.0) }
            else if hsv_keys.contains(&(i, false)) { hsv(a, b, c) }
            else { let k = if a.max(b).max(c) <= 1.0 { 255.0 } else { 1.0 }; [(a * k) as u8, (b * k) as u8, (c * k) as u8] };
        Color32::from_rgb(r, g, b)
    }).collect();
    // Water regions are white in the files; show them as deep blue.
    let area_colors: Vec<Color32> = area_colors.into_iter().map(|c: Color32| if c.r().min(c.g()).min(c.b()) >= 245 { Color32::from_rgb(16, 42, 92) } else { c }).collect();
    let mut data = Data { area_colors, areas, w, h, rgb: img.into_raw(), at: vec![u16::MAX; w * h], regions, countries, cells, by_province, area_keys, water };
    for i in 0..w * h {
        if let Some(&c) = data.by_province.get(&data.id(i)) {
            data.at[i] = c;
            let (x, y, cell) = (i % w, i / w, &mut data.cells[c as usize]);
            cell.min = [cell.min[0].min(x), cell.min[1].min(y)];
            cell.max = [cell.max[0].max(x), cell.max[1].max(y)];
        }
    }
    Ok(data)
}

/// Mod folders whose files shape the map.
const WATCHED: [&str; 3] = ["common/strategic_regions", "common/history/states", "map_data/state_regions"];

/// True if a change at `path` (file or folder) inside the mod changes the map.
pub fn affects(mod_root: &Path, path: &Path) -> bool { under(mod_root, path, &WATCHED) }

/// True if `path` is inside one of the mod's `folders`, or holds one.
pub fn under(mod_root: &Path, path: &Path, folders: &[&str]) -> bool {
    let Ok(rel) = path.strip_prefix(mod_root) else { return false };
    let rel = format!("{}/", rel.to_string_lossy().replace('\\', "/").to_lowercase());
    // Inside a watched folder, or a folder holding one.
    rel != "/" && folders.iter().any(|w| { let w = format!("{w}/"); rel.starts_with(&w) || w.starts_with(&rel) })
}

/// State colours, country colours, province lines, strategic regions.
fn render(d: &Data) -> [Tiles; 7] {
    let region = |c: u16| d.cells.get(c as usize).map_or(NONE, |c| c.region);
    let owner = |c: u16| d.cells.get(c as usize).map_or(NONE, |c| c.country);
    let near = |x: usize, y: usize, step: usize| {
        let i = y * d.w + x;
        [(x + step < d.w).then(|| i + step), (y + step < d.h).then(|| i + step * d.w)].into_iter().flatten()
    };
    let fill = |a: u16, countries: bool| match d.cells.get(a as usize) {
        None => Color32::from_gray(70),
        Some(c) if d.regions[c.region].sea || !countries => d.regions[c.region].color,
        Some(c) => d.countries.get(c.country).map_or(Color32::from_gray(95), |n| Color32::from_rgb(n.color[0], n.color[1], n.color[2])),
    };
    let sea = |c: u16| d.cells.get(c as usize).is_some_and(|c| d.regions[c.region].sea);
    // State colours, with state borders.
    let states = |x: usize, y: usize| {
        let a = d.at[y * d.w + x];
        if near(x, y, 1).any(|j| region(d.at[j]) != region(a)) { theme::BG } else { fill(a, false) }
    };
    // Countries with their own borders only; state borders are a separate layer.
    let owned = |x: usize, y: usize| {
        let a = d.at[y * d.w + x];
        if near(x, y, 1).any(|j| owner(d.at[j]) != owner(a) || sea(d.at[j]) != sea(a)) { theme::BG } else { fill(a, true) }
    };
    // Land and sea only, for when nothing else is shown.
    let plain = |x: usize, y: usize| {
        let a = d.at[y * d.w + x];
        if near(x, y, 1).any(|j| sea(d.at[j]) != sea(a)) { theme::BG }
        else if sea(a) || d.cells.get(a as usize).is_none() { fill(a, false) }
        else { Color32::from_gray(95) }
    };
    // Soft state borders, laid over countries or strategic regions.
    let outline = |x: usize, y: usize| {
        let a = d.at[y * d.w + x];
        if near(x, y, 1).any(|j| region(d.at[j]) != region(a)) { Color32::from_black_alpha(115) } else { Color32::TRANSPARENT }
    };
    let lines = |x: usize, y: usize| {
        let id = d.id(y * d.w + x);
        if near(x, y, 1).any(|j| d.id(j) != id) { Color32::from_black_alpha(75) } else { Color32::TRANSPARENT }
    };
    let area = |c: u16| d.regions.get(region(c)).map_or(NONE, |r| r.area);
    // All eight neighbours at a distance, so borders are even on every side.
    let differs = |x: usize, y: usize, step: isize| {
        let mine = area(d.at[y * d.w + x]);
        [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)].iter().any(|&(dx, dy)| {
            let (nx, ny) = (x as isize + dx * step, y as isize + dy * step);
            nx >= 0 && ny >= 0 && (nx as usize) < d.w && (ny as usize) < d.h && area(d.at[ny as usize * d.w + nx as usize]) != mine
        })
    };
    // Strategic regions alone: filled like countries.
    let strategic = |x: usize, y: usize| {
        let a = d.at[y * d.w + x];
        let color = d.area_colors.get(area(a)).copied().unwrap_or(Color32::from_gray(70));
        if near(x, y, 1).any(|j| area(d.at[j]) != area(a)) { theme::BG } else { color }
    };
    // Over countries: a solid band inside each region's edge, black outlined, country colour left in the middle.
    let band = |x: usize, y: usize| {
        let Some(&color) = d.area_colors.get(area(d.at[y * d.w + x])) else { return Color32::TRANSPARENT };
        if differs(x, y, 2) { Color32::BLACK }
        else if differs(x, y, 5) || differs(x, y, 8) { color }
        else if differs(x, y, 10) { Color32::BLACK }
        else { Color32::TRANSPARENT }
    };
    let tiles = |pixel: &dyn Fn(usize, usize) -> Color32| {
        let mut out: Tiles = vec![];
        for y0 in (0..d.h).step_by(TILE) {
            for x0 in (0..d.w).step_by(TILE) {
                let size = [TILE.min(d.w - x0), TILE.min(d.h - y0)];
                let pixels = (0..size[0] * size[1]).map(|i| pixel(x0 + i % size[0], y0 + i / size[0])).collect();
                out.push(([x0, y0], ColorImage::new(size, pixels)));
            }
        }
        out
    };
    [tiles(&states), tiles(&owned), tiles(&lines), tiles(&strategic), tiles(&band), tiles(&outline), tiles(&plain)]
}

fn upload(ctx: &egui::Context, img: ColorImage) -> TextureHandle {
    let options = TextureOptions { magnification: egui::TextureFilter::Nearest, ..TextureOptions::LINEAR };
    ctx.load_texture("map", img, options)
}

/// Highlight texture over the bounding box of one unit, with its position in map pixels.
struct Mask { unit: usize, min: Vec2, size: Vec2, texture: TextureHandle }

fn mask(ctx: &egui::Context, d: &Data, l: Layers, unit: usize, alpha: u8) -> Option<Mask> {
    let (mut min, mut max) = ([d.w, d.h], [0, 0]);
    for (i, c) in d.cells.iter().enumerate() {
        if d.unit(i as u16, l) == unit {
            min = [min[0].min(c.min[0]), min[1].min(c.min[1])];
            max = [max[0].max(c.max[0]), max[1].max(c.max[1])];
        }
    }
    if min[0] > max[0] || min[1] > max[1] { return None; }
    let (w, h) = (max[0] - min[0] + 1, max[1] - min[1] + 1);
    let step = w.max(h).div_ceil(TILE).max(1);
    let size = [w.div_ceil(step), h.div_ceil(step)];
    let pixels = (0..size[0] * size[1]).map(|i| {
        let at = (min[1] + i / size[0] * step) * d.w + min[0] + i % size[0] * step;
        if d.unit(d.at[at], l) == unit { Color32::from_white_alpha(alpha) } else { Color32::TRANSPARENT }
    }).collect();
    let texture = upload(ctx, ColorImage::new(size, pixels));
    Some(Mask { unit, min: egui::vec2(min[0] as f32, min[1] as f32), size: egui::vec2(w as f32, h as f32), texture })
}

/// What the map asks of the app.
pub enum Request { Reload, Go(Kind, String), /// What was clicked, or nothing to inspect.
    Select(Option<Target>),
    /// Ctrl + click: a province, and the state it is drawn in. `alone` is Alt + click.
    Transfer { province: String, state: Option<String>, alone: bool },
    NewState }

#[derive(Default)]
pub struct MapView {
    source: (PathBuf, PathBuf), task: Option<mpsc::Receiver<Result<(Data, [Tiles; 7]), String>>>, data: Option<Arc<Data>>,
    textures: [Vec<([usize; 2], TextureHandle)>; 7],
    layers: Layers, menu: Option<(String, String)>,
    /// State to keep lit after the map is redrawn.
    keep: Option<String>, shown: (bool, bool, bool), zoom: f32, center: Vec2, picked: Option<Mask>, hover: Option<Mask>, error: String,
}

impl MapView {
    /// True if this map is already loaded or loading, so it can be kept.
    pub fn has(&self, game: &Path, mod_root: &Path) -> bool {
        self.source.0 == game && self.source.1 == mod_root && self.error.is_empty()
    }
    pub fn load(game: PathBuf, mod_root: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let source = (game.clone(), mod_root.clone());
        std::thread::spawn(move || { let _ = tx.send(load(game, mod_root).map(|d| { let tiles = render(&d); (d, tiles) })); });
        Self { source, task: Some(rx), ..Default::default() }
    }
    /// Reads the files again. The old map and the view stay until the new one is ready.
    pub fn refresh(&mut self) {
        if self.source.0.as_os_str().is_empty() { return; }
        let next = Self::load(self.source.0.clone(), self.source.1.clone());
        self.task = next.task;
    }
    /// Tag and name of each country owning part of a state at game start.
    pub fn owners(&self, key: &str) -> Vec<(String, String)> {
        let Some(d) = &self.data else { return vec![] };
        d.cells.iter().filter(|c| d.regions[c.region].key == key).filter_map(|c| d.countries.get(c.country)).map(|c| (c.tag.clone(), c.name.clone())).collect()
    }
    /// Shows a new state name without reading the files again.
    pub fn rename(&mut self, key: &str, name: &str) {
        if let Some(r) = self.data.as_mut().and_then(Arc::get_mut).and_then(|d| d.regions.iter_mut().find(|r| r.key == key)) { r.name = name.to_owned(); }
    }
    /// `keys` is true while the map is the side in use.
    pub fn show(&mut self, ui: &mut egui::Ui, keys: bool) -> Option<Request> {
        if let Some(result) = self.task.as_ref().and_then(|r| r.try_recv().ok()) {
            self.task = None;
            match result {
                Ok((d, layers)) => {
                    for (slot, tiles) in self.textures.iter_mut().zip(layers) {
                        *slot = tiles.into_iter().map(|(at, img)| (at, upload(ui.ctx(), img))).collect();
                    }
                    // A first load starts centred; a refresh keeps the view.
                    if self.data.is_none() { self.center = egui::vec2(d.w as f32, d.h as f32) / 2.0; }
                    self.data = Some(Arc::new(d));
                    (self.picked, self.hover) = (None, None);
                    if let (Some(key), Some(d)) = (&self.keep, &self.data) {
                        if let Some(cell) = d.cells.iter().position(|c| d.regions[c.region].key == *key) {
                            self.picked = mask(ui.ctx(), d, self.layers, d.unit(cell as u16, self.layers), 130);
                        }
                    }
                    self.error.clear();
                }
                Err(e) => self.error = e,
            }
        }
        let Some(d) = self.data.clone() else {
            if self.task.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label("Drawing the map"); }); ui.ctx().request_repaint(); }
            else { ui.label(&self.error); }
            return None;
        };
        let mut request = None;
        if self.task.is_some() { ui.ctx().request_repaint(); }
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.layers.states, "Enable States").hand();
            ui.checkbox(&mut self.layers.provinces, "Enable Provinces").hand();
            ui.checkbox(&mut self.layers.countries, "Enable Countries").hand();
            ui.checkbox(&mut self.layers.regions, "Enable Strategic Regions").hand();
            if ui.button("Fit").hand().clicked() { self.zoom = 0.0; self.center = egui::vec2(d.w as f32, d.h as f32) / 2.0; }
            if ui.button("Reload").hand().on_hover_text("Read the map files again").clicked() { request = Some(Request::Reload); }
            if self.task.is_some() { ui.spinner(); ui.label("Updating"); }
            if !self.error.is_empty() { ui.colored_label(theme::ACCENT, &self.error); }
        });
        let l = self.layers;
        // Selection units differ with countries on, so old highlights go.
        if self.shown != (l.countries, l.regions, l.states) { self.shown = (l.countries, l.regions, l.states); self.picked = None; self.hover = None; self.keep = None; }
        let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let rect = response.rect;
        // Never zoom out past the point where the map stops filling the height.
        let fit = rect.height() / d.h as f32;
        if self.zoom <= 0.0 { self.zoom = fit; }
        self.center -= response.drag_delta() / self.zoom;
        // W A S D pan while the map is in use and nothing is being typed.
        if keys && !ui.ctx().wants_keyboard_input() {
            let (way, dt) = ui.input(|i| {
                let down = |k| if i.key_down(k) && !i.modifiers.any() { 1.0_f32 } else { 0.0 };
                (egui::vec2(down(egui::Key::D) - down(egui::Key::A), down(egui::Key::S) - down(egui::Key::W)), i.stable_dt.min(0.05))
            });
            if way != egui::Vec2::ZERO {
                self.center += way * (900.0 * dt / self.zoom);
                ui.ctx().request_repaint();
            }
        }
        let mouse = response.hover_pos();
        if let Some(m) = mouse {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            let next = (self.zoom * (scroll * 0.0013).exp()).clamp(fit, fit.max(16.0));
            // keep the point under the cursor still
            self.center += (m - rect.center()) * (1.0 / self.zoom - 1.0 / next);
            self.zoom = next;
        }
        // Left and right wrap around; top and bottom stop at the map edge.
        self.zoom = self.zoom.max(fit);
        let half = rect.height() / 2.0 / self.zoom;
        self.center.x = self.center.x.rem_euclid(d.w as f32);
        self.center.y = self.center.y.clamp(half, (d.h as f32 - half).max(half));
        let origin = rect.center() - self.center * self.zoom;
        let span = d.w as f32 * self.zoom;
        let copies: Vec<egui::Vec2> = (((rect.left() - origin.x) / span).floor() as i32..=((rect.right() - origin.x) / span).floor() as i32)
            .map(|k| egui::vec2(k as f32 * span, 0.0)).collect();
        let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
        // Drawn bottom to top: fills, province lines, then the strategic band.
        let bare = !l.countries && !l.regions;
        let visible = [(0, l.states && bare), (6, !l.states && bare), (1, l.countries), (3, l.regions && !l.countries),
            (5, l.states && !bare), (2, l.provinces), (4, l.regions && l.countries)];
        for (at, t) in visible.iter().filter(|x| x.1).flat_map(|x| &self.textures[x.0]) {
            let min = origin + egui::vec2(at[0] as f32, at[1] as f32) * self.zoom;
            for &shift in &copies { painter.image(t.id(), Rect::from_min_size(min + shift, t.size_vec2() * self.zoom), uv, Color32::WHITE); }
        }
        let under = mouse.and_then(|m| {
            let p = (m - origin) / self.zoom;
            let x = (p.x.rem_euclid(d.w as f32) as usize).min(d.w - 1);
            (p.y >= 0.0 && (p.y as usize) < d.h).then(|| p.y as usize * d.w + x)
        });
        let cell = under.map_or(u16::MAX, |i| d.at[i]);
        let unit = d.unit(cell, l);
        if unit == NONE { self.hover = None; }
        else if self.hover.as_ref().is_none_or(|h| h.unit != unit) { self.hover = mask(ui.ctx(), &d, l, unit, 60); }
        if keys && !ui.ctx().wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.picked = None;
            self.keep = None;
            request = Some(Request::Select(None));
        }
        let (command, alt) = ui.input(|i| (i.modifiers.command, i.modifiers.alt));
        if response.clicked() && (command || alt) {
            // Editing: the selection stays as it is.
            let region = d.cells.get(cell as usize).map(|c| &d.regions[c.region]);
            if let Some(i) = under.filter(|_| region.is_none_or(|r| !r.sea)) {
                request = Some(Request::Transfer { province: format!("x{:06X}", d.id(i)), state: region.map(|r| r.key.clone()), alone: alt });
            }
        } else if response.clicked() {
            self.picked = (unit != NONE).then(|| mask(ui.ctx(), &d, l, unit, 130)).flatten();
            // One layer alone inspects its own kind; both or neither inspect states.
            let target = d.cells.get(cell as usize).and_then(|c| {
                let r = &d.regions[c.region];
                let country = d.countries.get(c.country);
                match (l.countries, l.regions) {
                    (true, false) => country.map(|n| Target::Country(n.tag.clone(), n.name.clone())),
                    (false, true) => d.area_keys.get(r.area).filter(|k| !d.water.contains(*k)).map(|k| Target::Region(k.clone())),
                    _ => (l.states && !r.sea).then(|| Target::State(r.key.clone(), country.map(|n| n.tag.clone()))),
                }
            });
            self.keep = match &target { Some(Target::State(k, _)) => Some(k.clone()), _ => None };
            request = Some(Request::Select(target));
        }
        // Right click on a state opens its menu; the state is remembered while the menu is up.
        if response.secondary_clicked() {
            self.menu = d.cells.get(cell as usize).map(|c| (d.regions[c.region].key.clone(), d.regions[c.region].name.clone()));
        }
        if let Some((key, name)) = &self.menu {
            response.context_menu(|ui| {
                ui.set_min_width(220.0);
                ui.label(egui::RichText::new(name).strong().color(theme::ACCENT));
                ui.separator();
                ui.menu_button("Go to", |ui| {
                    ui.set_min_width(220.0);
                    for kind in Kind::ALL {
                        if ui.button(kind.label()).hand().clicked() { request = Some(Request::Go(kind, key.clone())); ui.close(); }
                    }
                }).response.hand();
                ui.separator();
                ui.label(egui::RichText::new("World").strong().color(theme::MUTED));
                if ui.button("New State").hand().clicked() { request = Some(Request::NewState); ui.close(); }
                // Not built yet.
                let _ = ui.button("Edit Provinces").hand();
            });
        }
        for m in [&self.picked, &self.hover].into_iter().flatten() {
            for &shift in &copies { painter.image(m.texture.id(), Rect::from_min_size(origin + m.min * self.zoom + shift, m.size * self.zoom), uv, Color32::WHITE); }
        }
        let label = |at: Pos2, text: String| {
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(18.0), theme::TEXT);
            painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(8.0), 8.0, theme::SURFACE);
            painter.galley(at, galley, theme::TEXT);
        };
        if let Some(m) = self.picked.as_ref().filter(|_| l.regions && !l.countries) {
            if let Some(a) = d.areas.get(m.unit) { label(rect.left_top() + egui::vec2(16.0, 16.0), format!("{a}\nStrategic region")); }
        } else if let Some(m) = &self.picked {
            let found = if l.countries { d.cells.get(m.unit).map(|c| (c.region, c.country)) } else { Some((m.unit, NONE)) };
            if let Some((r, c)) = found {
                let mut text = format!("{}\n{}", d.regions[r].name, d.regions[r].key);
                if let Some(a) = d.areas.get(d.regions[r].area) { text += &format!("\nStrategic region: {a}"); }
                if let Some(c) = d.countries.get(c) {
                    text += &format!("\n\n{} ({})\nType: {}\nCultures: {}", c.name, c.tag, c.kind, c.cultures.join(", "));
                } else if l.countries { text += "\n\nNo owner"; }
                label(rect.left_top() + egui::vec2(16.0, 16.0), text);
            }
        }
        if let Some(i) = under {
            let state = d.cells.get(cell as usize).map_or("No state", |c| d.regions[c.region].name.as_str());
            let country = d.cells.get(cell as usize).and_then(|c| d.countries.get(c.country)).filter(|_| l.countries);
            let country = country.map_or(String::new(), |c| format!("   {}", c.name));
            label(rect.left_bottom() + egui::vec2(16.0, -36.0), format!("x{:06X}   {state}{country}", d.id(i)));
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layers_do_not_hide_each_other() {
        let (w, h) = (60, 30);
        let region = |area| Region { key: String::new(), name: String::new(), color: Color32::GRAY, sea: false, area };
        let cell = |region| Cell { region, country: NONE, min: [0, 0], max: [59, 29] };
        let d = Data { area_colors: vec![Color32::RED, Color32::GREEN], areas: vec![], w, h, rgb: vec![0; w * h * 3],
            at: (0..w * h).map(|i| (i % w >= 30) as u16).collect(), regions: vec![region(0), region(1)], countries: vec![], cells: vec![cell(0), cell(1)], by_province: HashMap::new(), area_keys: vec![], water: Default::default() };
        let layers = render(&d);
        let at = |layer: usize, x: usize| layers[layer][0].1.pixels[15 * w + x];
        assert_eq!((at(3, 10), at(3, 40)), (Color32::RED, Color32::GREEN));
        assert_eq!((at(4, 29), at(4, 25), at(4, 34), at(4, 10)), (Color32::BLACK, Color32::RED, Color32::GREEN, Color32::TRANSPARENT));
    }
}

#[cfg(test)]
mod merge_tests {
    #[test]
    fn mod_entries_apply_over_game() {
        let root = std::env::temp_dir().join("se_merge_test");
        let _ = std::fs::remove_dir_all(&root);
        let (game, ours) = (root.join("game"), root.join("mod"));
        for (dir, name, text) in [(&game, "a.txt", "x = { old } y = { keep }"), (&ours, "z.txt", "REPLACE:x = { new } INJECT:y = { more }")] {
            std::fs::create_dir_all(dir.join("d")).unwrap();
            std::fs::write(dir.join("d").join(name), text).unwrap();
        }
        let got: Vec<String> = super::entries([&game, &ours], "d").unwrap().iter().map(|e| e.join(" ")).collect();
        assert_eq!(got, ["x = { new }", "y = { keep more }"]);
    }
}

#[cfg(test)]
mod watch_tests {
    use std::path::Path;
    #[test]
    fn only_map_folders_refresh() {
        let hit = |p: &str| super::affects(Path::new("m"), &Path::new("m").join(p));
        for p in ["common/strategic_regions/a.txt", "common/history/states/b.txt", "map_data/state_regions/c.txt", "common/history"] { assert!(hit(p), "{p}"); }
        for p in ["common/history/countries/a.txt", "common/laws/a.txt", "events/a.txt", "map_data/a.txt", "common/strategic_regions_old/a.txt", ""] { assert!(!hit(p), "{p}"); }
    }
}
