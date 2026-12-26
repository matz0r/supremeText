//! A small view of the laid-out text, including soft wraps and Markdown headings.

use crate::style;
use eframe::egui::{self, Galley, Mesh, Rect, Sense, Ui, pos2, vec2};

/// Returns a requested vertical scroll offset for the next frame.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    galley: &Galley,
    offset: f32,
    content: f32,
    visible: f32,
) -> Option<f32> {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0., ui.visuals().panel_fill);
    painter.vline(
        rect.left(),
        rect.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let scale = (rect.height() / content.max(1.)).min(0.13);
    let height = content * scale;
    let thumb = (visible * scale).max(10.).min(height);
    let travel = height - thumb;
    let limit = (content - visible).max(0.);
    let top = rect.top() + travel * offset / limit.max(1.);
    let viewport = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), thumb));
    let response = ui.interact(rect, ui.scope_id().with("minimap"), Sense::click_and_drag());
    let accent = style::accent(ui);
    let active = response.hovered() || response.dragged();
    painter.rect_filled(
        viewport,
        0.,
        accent.gamma_multiply(if active { 0.24 } else { 0.14 }),
    );
    painter.rect_filled(viewport.with_max_x(rect.left() + 2.), 0., accent);

    // Reuse the glyph quads for spacing and syntax colors. Sample at most
    // one row per point, even when the file has hundreds of thousands of lines.
    let mut mesh = Mesh::default();
    let mut next = 0;
    while let Some(row) = galley.rows.get(next) {
        let y = rect.top() + (row.pos.y + 6.) * scale;
        let h = (row.size.y * scale * 0.62).max(1.);
        let x = rect.left() + 4. + row.pos.x * 0.1;
        let visuals = &row.visuals;
        for quad in visuals.mesh.vertices[visuals.glyph_vertex_range.clone()]
            .as_chunks::<4>()
            .0
        {
            let left = x + quad[0].pos.x * 0.1;
            if left >= rect.right() {
                break;
            }
            let width = ((quad[1].pos.x - quad[0].pos.x) * 0.1).max(0.6);
            mesh.add_colored_rect(
                Rect::from_min_size(pos2(left, y), vec2(width, h)),
                quad[0].color.gamma_multiply(0.65),
            );
        }
        next += 1;
        let until = row.pos.y + 1. / scale;
        if galley.rows.get(next).is_some_and(|r| r.pos.y < until) {
            next += galley.rows[next..].partition_point(|r| r.pos.y < until);
        }
    }
    painter.add(mesh);
    if travel <= 0. {
        return None;
    }
    let response = response.on_hover_and_drag_cursor(egui::CursorIcon::PointingHand);
    if response.is_pointer_button_down_on() || response.clicked() || response.dragged() {
        let pointer = response.interact_pointer_pos()?;
        let grab = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
        let anchor = ui.data_mut(|data| {
            if !response.dragged() || response.drag_started() {
                let grab_y = if viewport.contains(grab) {
                    grab.y - top
                } else {
                    thumb / 2.
                };
                data.insert_temp(response.id, grab_y);
            }
            data.get_temp::<f32>(response.id).unwrap_or(thumb / 2.)
        });
        ui.ctx().request_repaint();
        return Some(((pointer.y - rect.top() - anchor) / travel).clamp(0., 1.) * limit);
    }
    None
}
