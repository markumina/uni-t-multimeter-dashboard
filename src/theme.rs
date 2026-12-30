use eframe::egui::{self, Color32, FontFamily, FontId, RichText, Stroke, TextStyle, Ui, Vec2};

pub const BG: Color32 = Color32::from_rgb(12, 18, 24);
pub const PANEL: Color32 = Color32::from_rgb(16, 24, 32);
pub const CARD: Color32 = Color32::from_rgb(21, 31, 40);
pub const RAISED: Color32 = Color32::from_rgb(29, 42, 53);
pub const BORDER: Color32 = Color32::from_rgb(42, 57, 68);
pub const TEXT: Color32 = Color32::from_rgb(231, 238, 242);
pub const MUTED: Color32 = Color32::from_rgb(146, 165, 177);
pub const ACCENT: Color32 = Color32::from_rgb(118, 228, 190);
pub const AMBER: Color32 = Color32::from_rgb(245, 191, 103);
pub const RED: Color32 = Color32::from_rgb(244, 127, 138);

pub fn setup(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = CARD;
    style.visuals.extreme_bg_color = PANEL;
    style.visuals.faint_bg_color = RAISED;
    style.visuals.selection.bg_fill = Color32::from_rgb(42, 85, 76);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.inactive.bg_fill = RAISED;
    style.visuals.widgets.inactive.weak_bg_fill = RAISED;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 58, 70);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(40, 58, 70);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, MUTED);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(45, 88, 78);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    for w in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
    ] {
        w.corner_radius = egui::CornerRadius::same(7);
    }
    style.spacing.item_spacing = Vec2::new(12.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 9.0);
    style.spacing.interact_size.y = 34.0;
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(15.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(14.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(12.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(26.0, FontFamily::Proportional),
    );
    ctx.set_style(style);
}
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(12)
        .inner_margin(20)
}
pub fn label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(MUTED));
}
pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(color));
        });
}
pub fn button(ui: &mut Ui, text: &str, primary: bool) -> egui::Response {
    let mut b = egui::Button::new(RichText::new(text).color(if primary { BG } else { TEXT }))
        .min_size(egui::vec2(0.0, 34.0));
    if primary {
        b = b.fill(ACCENT).stroke(Stroke::NONE);
    }
    ui.add(b)
}
pub fn logo(ui: &mut Ui, size: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 8, RAISED);
    let points = [
        (0.18, 0.56),
        (0.34, 0.56),
        (0.43, 0.28),
        (0.59, 0.75),
        (0.69, 0.46),
        (0.84, 0.46),
    ]
    .into_iter()
    .map(|(x, y)| r.min + egui::vec2(x * size, y * size))
    .collect();
    p.add(egui::Shape::line(points, Stroke::new(2.3_f32, ACCENT)));
}
