//! "Midnight Velvet": soft dark surfaces, rounded shapes, one rose accent.
use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

pub const BG: Color32 = Color32::from_rgb(18, 17, 24);
pub const SURFACE: Color32 = Color32::from_rgb(26, 24, 35);
pub const CARD: Color32 = Color32::from_rgb(35, 32, 47);
pub const HOVER: Color32 = Color32::from_rgb(53, 47, 70);
pub const TEXT: Color32 = Color32::from_rgb(242, 240, 248);
pub const MUTED: Color32 = Color32::from_rgb(170, 164, 190);
pub const ACCENT: Color32 = Color32::from_rgb(255, 111, 156);
const ACCENT_SOFT: Color32 = Color32::from_rgb(88, 38, 62);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // Points scrolled per wheel notch; egui starts at 40.
    ctx.options_mut(|o| o.input_options.line_scroll_speed = 130.0);
    ctx.all_styles_mut(|s| {
        for f in s.text_styles.values_mut() { f.size *= 1.35; }
        s.spacing.button_padding = egui::vec2(14.0, 7.0);
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        let mut v = Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = SURFACE;
        v.extreme_bg_color = Color32::from_rgb(11, 10, 16);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT_SOFT;
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        v.indent_has_left_vline = false;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(10);
            w.bg_stroke = Stroke::NONE;
            w.weak_bg_fill = CARD;
            w.bg_fill = HOVER;
        }
        v.widgets.hovered.weak_bg_fill = HOVER;
        v.widgets.active.weak_bg_fill = ACCENT_SOFT;
        v.window_corner_radius = CornerRadius::same(16);
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_stroke = Stroke::new(1.0_f32, HOVER);
        s.visuals = v;
    });
}

/// Controls that sit flush with their panel until hovered.
pub fn flat(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.selection.stroke = Stroke::NONE;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
}

/// Primary action: same shape as the rest, tinted with the accent.
pub fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    let label = egui::RichText::new(text).color(ACCENT).strong();
    ui.add(egui::Button::new(label).fill(ACCENT_SOFT)).hand().clicked()
}

/// Rounded initial tile so each mod is easy to spot.
pub fn monogram(ui: &mut egui::Ui, name: &str) {
    const TINTS: [Color32; 5] = [ACCENT, Color32::from_rgb(170, 140, 255), Color32::from_rgb(90, 200, 250),
        Color32::from_rgb(110, 220, 170), Color32::from_rgb(255, 184, 108)];
    let tint = TINTS[name.bytes().map(usize::from).sum::<usize>() % TINTS.len()];
    let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(14), tint);
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(26.0), BG);
}

/// Round play button. The triangle is painted, so no font glyph is needed.
pub fn play_button(ui: &mut egui::Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(23.0, 23.0), egui::Sense::click());
    let (fill, icon) = if response.hovered() { (ACCENT, BG) } else { (ACCENT_SOFT, ACCENT) };
    let c = rect.center();
    ui.painter().circle_filled(c, 11.5, fill);
    let points = vec![c + egui::vec2(-3.0, -5.0), c + egui::vec2(5.5, 0.0), c + egui::vec2(-3.0, 5.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, icon, Stroke::NONE));
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Launch mod").clicked()
}

/// egui's `interact_cursor` setting is not applied by its widgets, so each clickable asks for the hand.
pub trait Hand { fn hand(self) -> Self; }
impl Hand for egui::Response {
    fn hand(self) -> Self { self.on_hover_cursor(egui::CursorIcon::PointingHand) }
}
