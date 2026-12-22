//! An equalizer: a curve with a handle for each range of tones.

use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use synapse_rs::settings::{Bands, FREQUENCIES, HIGHEST_GAIN};

use crate::widgets;

const HIGHEST: f32 = HIGHEST_GAIN as f32;

/// The space for a line of text below it.
const BELOW: f32 = 28.0;

/// Shows it as large as there is space, and returns whether somebody changed it.
pub fn show(ui: &mut Ui, gains: &mut Bands) -> bool {
    let size = Vec2::new(ui.available_width(), (ui.available_height() - BELOW).clamp(200.0, 460.0));
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let plot = Rect::from_min_max(area.min + Vec2::new(48.0, 14.0), area.max - Vec2::new(10.0, 32.0));
    let width = plot.width() / gains.len() as f32;
    let place = |band: usize, gain: f32| {
        let x = plot.left() + width * (band as f32 + 0.5);
        Pos2::new(x, plot.center().y - gain / HIGHEST * plot.height() / 2.0)
    };

    let mut changed = false;
    let mut active = None;
    for band in 0..gains.len() {
        let column = Rect::from_center_size(
            Pos2::new(place(band, 0.0).x, plot.center().y),
            Vec2::new(width, plot.height() + 24.0),
        );
        let response = ui.interact(column, ui.scope_id().with(("band", band)), Sense::click_and_drag());
        let name = format!("{} in dB", frequency(FREQUENCIES[band]));
        response.widget_info(|| egui::WidgetInfo::slider(true, gains[band].into(), &name));
        let mut gain = gains[band];
        if response.double_clicked() {
            gain = 0;
        } else if response.is_pointer_button_down_on()
            && let Some(at) = response.interact_pointer_pos()
        {
            gain = ((plot.center().y - at.y) / (plot.height() / 2.0) * HIGHEST).round() as i8;
            response.request_focus();
        }
        if response.has_focus() {
            // Otherwise the arrows would go to the next thing in the window.
            let filter = egui::EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
            let is_pressed = |key| ui.input(|input| input.key_pressed(key));
            gain += i8::from(is_pressed(egui::Key::ArrowUp)) - i8::from(is_pressed(egui::Key::ArrowDown));
        }
        gain = gain.clamp(-HIGHEST_GAIN, HIGHEST_GAIN);
        changed |= gain != gains[band];
        gains[band] = gain;
        if response.hovered() || response.has_focus() || response.dragged() {
            active = Some(band);
        }
        response.on_hover_cursor(CursorIcon::ResizeVertical);
    }

    let (visuals, painter) = (ui.visuals(), ui.painter());
    let (weak, accent) = (visuals.weak_text_color(), widgets::accent(ui));
    let font = FontId::proportional(12.0);
    for gain in [-12, -6, 0, 6, 12_i8] {
        let y = place(0, gain.into()).y;
        let strength = if gain == 0 { 0.9 } else { 0.35 };
        let line = Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color.gamma_multiply(strength));
        painter.hline(plot.x_range(), y, line);
        let label = if gain == 0 { "0 dB".into() } else { format!("{gain:+}") };
        painter.text(Pos2::new(plot.left() - 8.0, y), Align2::RIGHT_CENTER, label, font.clone(), weak);
    }

    let points: Vec<Pos2> = (0..gains.len()).map(|band| place(band, gains[band].into())).collect();
    let curve = curve(&points, plot);
    painter.add(Shape::mesh(below(&curve, plot, accent)));
    painter.add(Shape::line(curve, Stroke::new(2.0, accent)));

    for (band, point) in points.into_iter().enumerate() {
        let is_active = active == Some(band);
        let line = if is_active { accent } else { visuals.widgets.noninteractive.bg_stroke.color };
        painter.vline(point.x, plot.y_range(), Stroke::new(1.0, line.gamma_multiply(0.6)));
        painter.circle(point, if is_active { 8.0 } else { 6.0 }, visuals.panel_fill, Stroke::new(2.5, accent));
        let color = if is_active { visuals.strong_text_color() } else { weak };
        let below = Pos2::new(point.x, area.bottom() - 14.0);
        painter.text(below, Align2::CENTER_CENTER, frequency(FREQUENCIES[band]), font.clone(), color);
        if is_active {
            let (above, side) =
                if gains[band] > 9 { (18.0, Align2::CENTER_TOP) } else { (-14.0, Align2::CENTER_BOTTOM) };
            let label = if gains[band] == 0 { "0 dB".into() } else { format!("{:+} dB", gains[band]) };
            painter.text(point + Vec2::new(0.0, above), side, label, FontId::proportional(13.0), color);
        }
    }
    changed
}

/// A smooth line through the points that goes on to both sides. It never goes further up or down than they do.
fn curve(points: &[Pos2], plot: Rect) -> Vec<Pos2> {
    const PIECES: usize = 16;
    let rise = |index: usize| points[index + 1].y - points[index].y;
    // How steep it is at a point: flat, unless it goes the same way before and after it.
    let slope = |index: usize| {
        if index == 0 || index + 1 == points.len() {
            return 0.0;
        }
        let (before, after) = (rise(index - 1), rise(index));
        if before * after <= 0.0 { 0.0 } else { 2.0 * before * after / (before + after) }
    };
    let mut line = vec![Pos2::new(plot.left(), points[0].y)];
    for index in 0..points.len() - 1 {
        let (from, to) = (points[index], points[index + 1]);
        for piece in 0..PIECES {
            let t = piece as f32 / PIECES as f32;
            let (square, cube) = (t * t, t * t * t);
            let y = (2.0 * cube - 3.0 * square + 1.0) * from.y
                + (cube - 2.0 * square + t) * slope(index)
                + (3.0 * square - 2.0 * cube) * to.y
                + (cube - square) * slope(index + 1);
            line.push(Pos2::new(from.x + (to.x - from.x) * t, y));
        }
    }
    let last = points[points.len() - 1];
    line.extend([last, Pos2::new(plot.right(), last.y)]);
    line
}

/// The area between the curve and the line in the middle.
fn below(curve: &[Pos2], plot: Rect, color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (index, point) in (0..).step_by(2).zip(curve) {
        let strength = (point.y - plot.center().y).abs() / plot.height();
        mesh.colored_vertex(*point, color.gamma_multiply(0.12 + 0.5 * strength));
        mesh.colored_vertex(Pos2::new(point.x, plot.center().y), color.gamma_multiply(0.04));
        if index > 0 {
            mesh.add_triangle(index - 2, index - 1, index);
            mesh.add_triangle(index - 1, index, index + 1);
        }
    }
    mesh
}

fn frequency(hertz: u16) -> String {
    if hertz < 1000 { format!("{hertz} Hz") } else { format!("{} kHz", hertz / 1000) }
}
