//! Two tab groups, the map and the files: tabbed together or split, moved by dragging a tab.
use crate::theme;
use eframe::egui::{self, pos2, Color32, CursorIcon, Pos2, Rect, Sense, Stroke};

/// Height of a tab strip. Dropping a tab here joins the groups.
pub const STRIP: f32 = 46.0;
const GAP: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side { Left, Right, Top, Bottom }

#[derive(Clone, Copy, PartialEq)]
pub enum Group { Map, Files }

pub struct Dock {
    /// Side the map is on; `None` means one shared strip.
    pub map_side: Option<Side>,
    /// Part of the space taken by the left or top pane.
    share: f32,
    dragging: Option<Group>,
}
impl Default for Dock { fn default() -> Self { Self { map_side: None, share: 0.5, dragging: None } } }

/// The part of `area` on one side of the divider, `share` being the left or top part.
fn half(area: Rect, side: Side, share: f32) -> Rect {
    let x = area.left() + (area.width() - GAP) * share;
    let y = area.top() + (area.height() - GAP) * share;
    match side {
        Side::Left => Rect::from_min_max(area.min, pos2(x, area.bottom())),
        Side::Right => Rect::from_min_max(pos2(x + GAP, area.top()), area.max),
        Side::Top => Rect::from_min_max(area.min, pos2(area.right(), y)),
        Side::Bottom => Rect::from_min_max(pos2(area.left(), y + GAP), area.max),
    }
}

fn opposite(s: Side) -> Side {
    match s { Side::Left => Side::Right, Side::Right => Side::Left, Side::Top => Side::Bottom, Side::Bottom => Side::Top }
}

/// Edge the pointer is near, or `None` for the middle and the tab strips.
fn zone(area: Rect, strips: &[Rect], p: Pos2) -> Option<Side> {
    if strips.iter().any(|s| s.contains(p)) { return None; }
    let (x, y) = ((p.x - area.left()) / area.width(), (p.y - area.top()) / area.height());
    let (d, side) = [(x, Side::Left), (1.0 - x, Side::Right), (y, Side::Top), (1.0 - y, Side::Bottom)]
        .into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
    (d < 0.3).then_some(side)
}

impl Dock {
    /// Rectangles of the map and files panes when split.
    pub fn split(&self, area: Rect) -> Option<(Rect, Rect)> {
        let s = self.map_side?;
        Some((half(area, s, self.share), half(area, opposite(s), self.share)))
    }

    pub fn drag(&mut self, group: Group) { self.dragging = Some(group); }

    /// The bar between two panes; drag it to resize them.
    pub fn divider(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some(side) = self.map_side else { return };
        let across = matches!(side, Side::Left | Side::Right);
        let first = half(area, if across { Side::Left } else { Side::Top }, self.share);
        let bar = if across { Rect::from_min_max(pos2(first.right(), area.top()), pos2(first.right() + GAP, area.bottom())) }
            else { Rect::from_min_max(pos2(area.left(), first.bottom()), pos2(area.right(), first.bottom() + GAP)) };
        let r = ui.interact(bar, egui::Id::new("divider"), Sense::drag())
            .on_hover_and_drag_cursor(if across { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
        if let Some(p) = r.interact_pointer_pos() {
            let at = if across { (p.x - area.left()) / area.width() } else { (p.y - area.top()) / area.height() };
            self.share = at.clamp(0.2, 0.8);
        }
        let color = if r.hovered() || r.dragged() { theme::ACCENT } else { theme::HOVER };
        ui.painter().rect_filled(bar, 0.0, color);
    }

    /// While a tab is dragged, shows where it would land; on release moves it there.
    pub fn drop_tab(&mut self, ctx: &egui::Context, area: Rect, strips: &[Rect]) {
        let Some(group) = self.dragging else { return };
        let (pointer, down, escape) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
        let Some(p) = pointer.filter(|p| !escape && area.contains(*p)) else {
            if escape || !down { self.dragging = None; }
            return;
        };
        let side = zone(area, strips, p);
        if down {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            let target = side.map_or(area, |s| half(area, s, 0.5));
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            painter.rect(target, 6.0, theme::ACCENT.gamma_multiply(0.18), Stroke::new(2.0_f32, theme::ACCENT), egui::StrokeKind::Inside);
            let name = if group == Group::Map { "Map" } else { "Files" };
            let galley = painter.layout_no_wrap(name.to_owned(), egui::FontId::proportional(18.0), Color32::WHITE);
            let at = p + egui::vec2(14.0, 14.0);
            painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(8.0), 8.0, theme::CARD);
            painter.galley(at, galley, Color32::WHITE);
            ctx.request_repaint();
            return;
        }
        self.dragging = None;
        let new = side.map(|s| if group == Group::Map { s } else { opposite(s) });
        if new != self.map_side { self.share = 0.5; }
        self.map_side = new;
    }
}
