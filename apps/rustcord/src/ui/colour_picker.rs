//! Discord's colour picker: a square of shades, a strip of hues, the colour's
//! code to type or paste, and colours to start from.

use crate::i18n::tr;
use crate::style::{overlay, rgb, Theme};
use eframe::egui::{self, ecolor::Hsva, epaint::Mesh, pos2, vec2, Color32, Frame, Id, Margin, Rect, RichText, Rounding, Sense, Stroke, TextEdit, Ui};

/// Rows and columns the square of shades is painted in: a triangle blends
/// its corners in a line, which one big square of two would show.
const STEPS: usize = 16;

/// What stays while the picker is open: the hue and shade as they were
/// picked (black and grey have none of their own), and the code being typed.
#[derive(Clone, Default)]
struct Held {
    colour: Hsva,
    code: String,
    value: Option<u32>,
}

pub(super) fn number(c: Color32) -> u32 {
    (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32
}

/// `#5865f2`, `5865F2` or `#fff`.
fn read_code(code: &str) -> Option<u32> {
    let hex = code.trim().trim_start_matches('#');
    let long = match hex.len() {
        3 if hex.is_ascii() => hex.chars().flat_map(|c| [c, c]).collect(),
        6 => hex.to_string(),
        _ => return None,
    };
    if !long.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&long, 16).ok()
}

/// The picker, as wide as there is room. True when `value` changed.
pub(super) fn colour_picker(ui: &mut Ui, t: &Theme, id: Id, value: &mut u32, start_from: &[u32]) -> bool {
    let mut held = ui.data(|d| d.get_temp::<Held>(id)).unwrap_or_default();
    if held.value != Some(*value) {
        held = Held { colour: Hsva::from(rgb(*value)), code: format!("#{value:06X}"), value: Some(*value) };
    }
    let was = *value;
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 0.0;

    // Shades: more colour to the right, darker to the bottom.
    let (square, resp) = ui.allocate_exact_size(vec2(width, 140.0), Sense::click_and_drag());
    super::a11y(&resp, egui::WidgetType::ColorButton, tr("Shade"));
    let shade = |s: f32, v: f32| Color32::from(Hsva::new(held.colour.h, s, v, 1.0));
    let mut mesh = Mesh::default();
    for row in 0..=STEPS {
        for col in 0..=STEPS {
            let (x, y) = (col as f32 / STEPS as f32, row as f32 / STEPS as f32);
            mesh.colored_vertex(square.lerp_inside(vec2(x, y)), shade(x, 1.0 - y));
            if row < STEPS && col < STEPS {
                let i = (row * (STEPS + 1) + col) as u32;
                let below = i + STEPS as u32 + 1;
                mesh.add_triangle(i, i + 1, below);
                mesh.add_triangle(i + 1, below, below + 1);
            }
        }
    }
    ui.painter().add(mesh);
    let mut moved = false;
    if let Some(p) = resp.interact_pointer_pos() {
        held.colour.s = ((p.x - square.left()) / square.width()).clamp(0.0, 1.0);
        held.colour.v = 1.0 - ((p.y - square.top()) / square.height()).clamp(0.0, 1.0);
        moved = true;
    }
    resp.on_hover_cursor(egui::CursorIcon::Crosshair);
    ui.add_space(12.0);

    let (strip, resp) = ui.allocate_exact_size(vec2(width, 12.0), Sense::click_and_drag());
    super::a11y(&resp, egui::WidgetType::Slider, tr("Hue"));
    let mut mesh = Mesh::default();
    for i in 0..=36u32 {
        let x = strip.left() + strip.width() * i as f32 / 36.0;
        let c = Color32::from(Hsva::new(i as f32 / 36.0, 1.0, 1.0, 1.0));
        mesh.colored_vertex(pos2(x, strip.top()), c);
        mesh.colored_vertex(pos2(x, strip.bottom()), c);
        if i > 0 {
            let n = i * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    ui.painter().add(mesh);
    if let Some(p) = resp.interact_pointer_pos() {
        // (Not quite the whole way round: the end is the start's red again.)
        held.colour.h = ((p.x - strip.left()) / strip.width()).clamp(0.0, 0.999);
        moved = true;
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if moved {
        *value = number(Color32::from(held.colour));
        held.code = format!("#{value:06X}");
    }
    let knob = |at: egui::Pos2, c: Color32| {
        ui.painter().circle(at, 8.0, c, Stroke::new(2.0_f32, Color32::WHITE));
        ui.painter().circle_stroke(at, 9.0, Stroke::new(1.0_f32, Color32::from_black_alpha(110)));
    };
    knob(pos2(square.left() + square.width() * held.colour.s, square.bottom() - square.height() * held.colour.v), rgb(*value));
    knob(pos2(strip.left() + strip.width() * held.colour.h, strip.center().y), Color32::from(Hsva::new(held.colour.h, 1.0, 1.0, 1.0)));
    ui.add_space(12.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (dot, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
        ui.painter().rect(dot, 8.0, rgb(*value), Stroke::new(1.0_f32, overlay(0.2)));
        Frame::none().fill(super::select::field_fill(t)).stroke(Stroke::new(1.0_f32, overlay(0.2))).rounding(8.0).inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
            let code = ui.add(TextEdit::singleline(&mut held.code).id(id.with("code")).frame(false).char_limit(9).desired_width(ui.available_width()));
            super::a11y(&code, egui::WidgetType::TextEdit, tr("Colour code"));
            if let Some(c) = read_code(&held.code).filter(|_| code.changed()) {
                *value = c;
                held.colour = Hsva::from(rgb(c));
            }
        });
    });

    if !start_from.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new(tr("From your avatar")).size(12.0).color(t.header_secondary));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (i, c) in start_from.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                let resp = ui.interact(r, id.with(("from", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let code = format!("#{c:06X}");
                super::a11y(&resp, egui::WidgetType::Button, &code);
                let ring = if *value == *c { Stroke::new(2.0_f32, t.header_primary) } else { Stroke::new(1.0_f32, overlay(if resp.hovered() { 0.5 } else { 0.2 })) };
                ui.painter().rect(r, Rounding::same(6.0), rgb(*c), ring);
                if resp.on_hover_text(&code).clicked() {
                    *value = *c;
                    held = Held { colour: Hsva::from(rgb(*c)), code, value: None };
                }
            }
        });
    }
    held.value = Some(*value);
    ui.data_mut(|d| d.insert_temp(id, held));
    *value != was
}

/// Where the colour picker keeps nothing but its own state, a small swatch
/// that says what it is set to.
pub(super) fn swatch(ui: &mut Ui, t: &Theme, size: egui::Vec2, colour: Option<u32>, label: &str) -> (Rect, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    super::a11y(&resp, egui::WidgetType::ColorButton, label);
    let fill = colour.map_or(overlay(0.08), rgb);
    let edge = if resp.hovered() || resp.has_focus() { Stroke::new(2.0_f32, t.header_primary) } else { Stroke::new(1.0_f32, overlay(0.2)) };
    ui.painter().rect(r, 8.0, fill, edge);
    // The dropper, dark on a light colour.
    let light = colour.is_some_and(|c| !super::profile_theme::is_dark(c));
    let ink = if light { Color32::from_black_alpha(200) } else { Color32::WHITE };
    super::boosts::paint_icon(ui, "eyedropper", pos2(r.right() - 22.0, r.top() + 8.0), 14.0, ink);
    (r, resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_codes_are_read_as_people_write_them() {
        assert_eq!(read_code("#5865F2"), Some(0x5865F2));
        assert_eq!(read_code(" 5865f2 "), Some(0x5865F2));
        assert_eq!(read_code("#fa0"), Some(0xFFAA00));
        for wrong in ["", "#", "#58", "#5865F", "blurpl", "#+12345", "é1"] {
            assert_eq!(read_code(wrong), None, "{wrong}");
        }
    }
}
