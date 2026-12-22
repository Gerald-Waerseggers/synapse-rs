//! A drawing of a mouse, with a label for each of its buttons.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
};
use synapse_rs::action::Action;
use synapse_rs::devices::MouseModel;

use crate::widgets;

/// The outline of a mouse for the right hand from above, clockwise from its front. The middle is at 0, and all places
/// here are in about 8 cm.
const BODY: &[Pos2] = &[
    pos2(0.00, 0.00),
    pos2(0.18, 0.01),
    pos2(0.31, 0.06),
    pos2(0.385, 0.17),
    pos2(0.40, 0.35),
    pos2(0.385, 0.56),
    pos2(0.385, 0.78),
    pos2(0.405, 0.98),
    pos2(0.40, 1.17),
    pos2(0.34, 1.35),
    pos2(0.20, 1.49),
    pos2(0.00, 1.54),
    pos2(-0.20, 1.49),
    pos2(-0.34, 1.35),
    pos2(-0.40, 1.17),
    pos2(-0.395, 0.98),
    pos2(-0.37, 0.78),
    pos2(-0.375, 0.56),
    pos2(-0.40, 0.35),
    pos2(-0.385, 0.17),
    pos2(-0.31, 0.06),
    pos2(-0.18, 0.01),
];
/// The place for the thumb, which is behind the body.
const THUMB: &[Pos2] = &[
    pos2(-0.36, 0.50),
    pos2(-0.45, 0.62),
    pos2(-0.53, 0.76),
    pos2(-0.565, 0.91),
    pos2(-0.545, 1.05),
    pos2(-0.48, 1.19),
    pos2(-0.39, 1.30),
    pos2(-0.20, 1.20),
    pos2(-0.20, 0.70),
];
/// How far it reaches to the left, to the right and to the back.
const LEFT: f32 = -0.57;
const RIGHT: f32 = 0.41;
const BACK: f32 = 1.55;

/// Half the width of the strip between both buttons, and where the buttons end.
const STRIP: f32 = 0.055;
const BUTTONS_END: f32 = 0.64;

/// Where a button is.
struct Place {
    /// Which side of the drawing its label is on.
    is_left: bool,
    /// Where the line from the label goes.
    spot: Pos2,
    shape: Vec<Pos2>,
}

/// The place of a button. A mouse may have others, which only get a label.
fn place(id: &str) -> Option<Place> {
    let on = |is_left, spot, [x0, y0, x1, y1]: [f32; 4]| {
        // With its corners cut a little.
        let (x, y) = (0.2 * (x1 - x0), 0.2 * (y1 - y0).min(x1 - x0));
        let shape = [
            pos2(x0 + x, y0),
            pos2(x1 - x, y0),
            pos2(x1, y0 + y),
            pos2(x1, y1 - y),
            pos2(x1 - x, y1),
            pos2(x0 + x, y1),
            pos2(x0, y1 - y),
            pos2(x0, y0 + y),
        ];
        Some(Place { is_left, spot, shape: shape.into() })
    };
    match id {
        "left" => Some(Place { is_left: true, spot: pos2(-0.23, 0.22), shape: half(-1.0) }),
        "right" => Some(Place { is_left: false, spot: pos2(0.25, 0.12), shape: half(1.0) }),
        "forward" => on(true, pos2(-0.39, 0.47), [-0.415, 0.385, -0.365, 0.555]),
        "back" => on(true, pos2(-0.385, 0.67), [-0.41, 0.58, -0.36, 0.76]),
        "wheel-up" => on(false, pos2(0.0, 0.165), [-0.042, 0.12, 0.042, 0.215]),
        "wheel" => on(false, pos2(0.0, 0.27), [-0.042, 0.215, 0.042, 0.325]),
        "wheel-down" => on(false, pos2(0.0, 0.375), [-0.042, 0.325, 0.042, 0.42]),
        "dpi" => on(false, pos2(0.0, 0.535), [-0.035, 0.49, 0.035, 0.58]),
        _ => None,
    }
}

/// The left or the right button: a part of the body that ends at the strip in the middle and at a line across.
fn half(side: f32) -> Vec<Pos2> {
    let mut shape = curve(BODY);
    shape.retain(|point| point.x * side >= STRIP && point.y <= BUTTONS_END);
    let corners = [pos2(side * STRIP, 0.004), pos2(side * STRIP, BUTTONS_END - 0.035)];
    if side < 0.0 {
        shape.extend(corners)
    } else {
        shape.extend([corners[1], corners[0]])
    }
    shape
}

const LABEL: Vec2 = Vec2::new(172.0, 50.0);

/// Shows the mouse with what each button does. `chosen` is the button that was clicked on last, and `heard` the one
/// that was just pressed.
pub fn show(ui: &mut Ui, model: &MouseModel, actions: &[Action], chosen: &mut usize, heard: Option<usize>) {
    let size = Vec2::new(ui.available_width(), ui.available_height().clamp(360.0, 600.0));
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let space = Vec2::new(area.width() - 2.0 * LABEL.x - 50.0, area.height() - 24.0);
    let scale = (space.x / (RIGHT - LEFT)).min(space.y / BACK);
    let front = Pos2::new(area.center().x - (LEFT + RIGHT) / 2.0 * scale, area.center().y - BACK / 2.0 * scale);
    let on = |point: Pos2| front + point.to_vec2() * scale;
    let places: Vec<Option<Place>> = model.buttons.iter().map(|button| place(button.id)).collect();
    paint_body(ui, &on, scale, &places);

    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (index, place) in places.iter().enumerate() {
        let is_left = place.as_ref().map_or(left.len() < right.len(), |place| place.is_left);
        if is_left { left.push(index) } else { right.push(index) }
    }
    let accent = widgets::accent(ui);
    for (is_left, mut column) in [(true, left), (false, right)] {
        // From the front to the back, so that the lines do not cross.
        let depth = |index: &usize| places[*index].as_ref().map_or(BACK, |place| place.spot.y);
        column.sort_by(|one, other| depth(one).total_cmp(&depth(other)));
        let step = (area.height() / column.len().max(1) as f32).min(LABEL.y + 34.0);
        let top = area.center().y - step * column.len() as f32 / 2.0;
        for (row, index) in column.into_iter().enumerate() {
            let button = &model.buttons[index];
            let x = if is_left { area.left() + LABEL.x / 2.0 } else { area.right() - LABEL.x / 2.0 };
            let label = Rect::from_center_size(Pos2::new(x, top + step * (row as f32 + 0.5)), LABEL);
            let name = format!("{}: {}", button.name, actions[index].label());
            let response = ui.interact(label, ui.scope_id().with(("label", button.id)), Sense::click());
            let (is_chosen, is_heard) = (*chosen == index, heard == Some(index));
            widgets::paint_choice(ui, label, &response, &name, is_chosen);
            let mut is_clicked = response.on_hover_cursor(CursorIcon::PointingHand).clicked();

            if let Some(place) = &places[index] {
                let shape: Vec<Pos2> = place.shape.iter().map(|point| on(*point)).collect();
                let around = Rect::from_points(&shape);
                let part = ui.interact(around, ui.scope_id().with(("part", button.id)), Sense::click());
                let is_lit = is_chosen || is_heard;
                if is_lit || part.hovered() {
                    let color = accent.gamma_multiply(if is_heard { 0.85 } else { 0.3 });
                    ui.painter().add(filled(&shape, color, color));
                }
                let color = if is_lit { accent } else { ui.visuals().weak_text_color() };
                let line = Stroke::new(1.0, color.gamma_multiply(if is_lit || part.hovered() { 1.0 } else { 0.5 }));
                let start = if is_left { label.right_center() } else { label.left_center() };
                let bend = start + Vec2::new(if is_left { 14.0 } else { -14.0 }, 0.0);
                ui.painter().line(vec![start, bend, on(place.spot)], line);
                ui.painter().circle_filled(on(place.spot), 3.5, color);
                // The label says the same to people who do not see the drawing.
                is_clicked |= part.on_hover_cursor(CursorIcon::PointingHand).clicked();
            }
            if is_heard {
                ui.painter().rect_stroke(label, 8.0, Stroke::new(2.5, accent), StrokeKind::Inside);
            }
            paint_label(ui, label, button.name, &actions[index], actions[index] == button.usual());
            if is_clicked {
                *chosen = index;
            }
        }
    }
}

fn paint_label(ui: &Ui, rect: Rect, name: &str, action: &Action, is_usual: bool) {
    let visuals = ui.visuals();
    let color = if is_usual { visuals.text_color() } else { visuals.strong_text_color() };
    let write = |y: f32, text: &str, size: f32, color: Color32| {
        let mut text = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
        text.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 20.0);
        let galley = ui.painter().layout_job(text);
        let at = Align2::LEFT_CENTER.anchor_size(Pos2::new(rect.left() + 10.0, rect.top() + y), galley.size());
        ui.painter().galley(at.min, galley, color);
    };
    write(16.0, name, 11.5, visuals.weak_text_color());
    write(33.0, &action.label(), 14.0, color);
}

fn paint_body(ui: &Ui, on: &impl Fn(Pos2) -> Pos2, scale: f32, places: &[Option<Place>]) {
    let is_dark = ui.visuals().dark_mode;
    let gray = |dark: u8, light: u8| Color32::from_gray(if is_dark { dark } else { light });
    let painter = ui.painter();
    let to_screen = |points: &[Pos2]| points.iter().map(|point| on(*point)).collect::<Vec<_>>();
    let edge = Stroke::new(1.5, gray(92, 130));

    let thumb = to_screen(&curve(THUMB));
    painter.add(filled(&thumb, gray(46, 206), gray(30, 180)));
    painter.add(Shape::closed_line(thumb, Stroke::new(1.5, gray(74, 144))));
    let body = to_screen(&curve(BODY));
    painter.add(filled(&body, gray(60, 232), gray(36, 200)));
    painter.add(Shape::closed_line(body, edge));

    // The strip with the wheel is darker than the rest.
    let part = |[x0, y0, x1, y1]: [f32; 4]| Rect::from_min_max(on(pos2(x0, y0)), on(pos2(x1, y1)));
    painter.rect_filled(part([-STRIP, 0.004, STRIP, BUTTONS_END - 0.035]), 0.0, gray(26, 176));
    for (index, place) in places.iter().flatten().enumerate() {
        let shape = to_screen(&place.shape);
        let (inside, outside) = if index < 2 { (gray(72, 244), gray(50, 216)) } else { (gray(88, 214), gray(74, 196)) };
        painter.add(filled(&shape, inside, outside));
        painter.add(Shape::closed_line(shape, Stroke::new(1.0, gray(20, 140))));
    }
    let wheel = part([-0.042, 0.12, 0.042, 0.42]);
    painter.rect(wheel, 0.042 * scale, gray(20, 96), Stroke::new(1.0, gray(84, 60)), StrokeKind::Inside);
    for line in 1..12 {
        let y = wheel.top() + wheel.height() * line as f32 / 12.0;
        painter.hline(wheel.shrink(0.014 * scale).x_range(), y, Stroke::new(1.0, gray(64, 160)));
    }
}

/// Fills a shape that can be seen as a whole from its middle, which gets the first colour.
fn filled(shape: &[Pos2], inside: Color32, edge: Color32) -> Shape {
    let mut mesh = Mesh::default();
    let sum = shape.iter().fold(Vec2::ZERO, |sum, point| sum + point.to_vec2());
    mesh.colored_vertex((sum / shape.len() as f32).to_pos2(), inside);
    for point in shape {
        mesh.colored_vertex(*point, edge);
    }
    let count = shape.len() as u32;
    for index in 0..count {
        mesh.add_triangle(0, index + 1, (index + 1) % count + 1);
    }
    Shape::mesh(mesh)
}

/// A smooth line through these points, and back to the first one.
fn curve(points: &[Pos2]) -> Vec<Pos2> {
    const PIECES: usize = 10;
    let count = points.len();
    let pieces = (0..count).flat_map(|index| {
        let [a, b, c, d] = [count - 1, 0, 1, 2].map(|step| points[(index + step) % count].to_vec2());
        (0..PIECES).map(move |piece| {
            let t = piece as f32 / PIECES as f32;
            let bends = (a * 2.0 - b * 5.0 + c * 4.0 - d) * t * t + (b * 3.0 - a - c * 3.0 + d) * t * t * t;
            ((b * 2.0 + (c - a) * t + bends) / 2.0).to_pos2()
        })
    });
    pieces.collect()
}
