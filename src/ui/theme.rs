//! Visual system.
//!
//! Rules the whole window obeys, so no screen has to re-decide them:
//!
//! * One font family, five sizes, two weights. Numbers are monospace so
//!   columns line up and a changing digit does not shift the layout.
//! * One accent. Green, amber and red are reserved for state and nothing
//!   decorative is allowed to use them, so colour always means something.
//! * Motion is short and purposeful: 120–180 ms ease-out for feedback, one
//!   2.4 s breathing pulse for "this is live". Nothing loops for decoration,
//!   nothing bounces.
//! * Depth comes from value, not from borders everywhere: three panel tones
//!   and one hairline.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Id, Margin, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, TextStyle, Ui, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(0x07, 0x09, 0x0D);
pub const BG_TOP: Color32 = Color32::from_rgb(0x0C, 0x11, 0x19);
pub const PANEL: Color32 = Color32::from_rgb(0x0F, 0x13, 0x1A);
pub const PANEL_HI: Color32 = Color32::from_rgb(0x14, 0x19, 0x24);
pub const BORDER: Color32 = Color32::from_rgb(0x1D, 0x24, 0x31);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x2C, 0x37, 0x48);
pub const TEXT: Color32 = Color32::from_rgb(0xE9, 0xEF, 0xF8);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x93, 0xA0, 0xB4);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x5F, 0x6C, 0x80);
pub const ACCENT: Color32 = Color32::from_rgb(0x5B, 0x9D, 0xFF);
pub const ACCENT_SOFT: Color32 = Color32::from_rgba_premultiplied(0x1B, 0x2A, 0x42, 0xFF);
pub const OK: Color32 = Color32::from_rgb(0x38, 0xC7, 0x93);
pub const WARN: Color32 = Color32::from_rgb(0xE9, 0xB4, 0x4C);
pub const DANGER: Color32 = Color32::from_rgb(0xF0, 0x61, 0x6D);

pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 24.0;
pub const S6: f32 = 32.0;
pub const S7: f32 = 48.0;

pub const LABEL: f32 = 10.5;
pub const BODY: f32 = 13.0;
pub const HEADING: f32 = 15.5;
pub const METRIC: f32 = 26.0;

pub const FAST: f32 = 0.12;
pub const MED: f32 = 0.18;
pub const SLOW: f32 = 0.28;
/// One breath of the live indicator.
pub const BREATH: f32 = 2.4;

pub fn install(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let visuals = &mut style.visuals;

    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(0x08, 0x0B, 0x11);
    visuals.faint_bg_color = PANEL_HI;
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = DANGER;
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(12);

    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(7);
        widget.bg_stroke = Stroke::new(1.0_f32, BORDER);
    }
    widgets.noninteractive.bg_fill = PANEL;
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_DIM);
    widgets.inactive.bg_fill = PANEL_HI;
    widgets.inactive.weak_bg_fill = PANEL_HI;
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.hovered.bg_fill = Color32::from_rgb(0x1B, 0x22, 0x2F);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(0x1B, 0x22, 0x2F);
    widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_HI);
    widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.active.bg_fill = ACCENT_SOFT;
    widgets.active.weak_bg_fill = ACCENT_SOFT;
    widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT);

    style.spacing.item_spacing = Vec2::new(S2, S2);
    style.spacing.button_padding = Vec2::new(S3, S1 + 3.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.window_margin = Margin::same(12);
    style.spacing.indent = S4;

    style.text_styles = [
        (TextStyle::Small, FontId::new(LABEL, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(BODY, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(BODY, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(HEADING, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(BODY, FontFamily::Monospace)),
    ]
    .into();

    ctx.set_style(style);
}

// -- text ------------------------------------------------------------------ //

pub fn label(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).size(LABEL).color(TEXT_MUTED)
}

pub fn caps(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into().to_uppercase())
        .size(LABEL)
        .color(TEXT_MUTED)
        .extra_letter_spacing(0.9_f32)
}

pub fn body(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).size(BODY).color(TEXT)
}

pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).size(BODY).color(TEXT_DIM)
}

pub fn heading(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .size(HEADING)
        .color(TEXT)
        .strong()
}

pub fn metric(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .size(METRIC)
        .color(TEXT)
        .family(FontFamily::Monospace)
}

pub fn mono(text: impl Into<String>, color: Color32) -> egui::RichText {
    egui::RichText::new(text.into())
        .size(BODY)
        .color(color)
        .family(FontFamily::Monospace)
}

pub fn mono_small(text: impl Into<String>, color: Color32) -> egui::RichText {
    egui::RichText::new(text.into())
        .size(LABEL + 1.5)
        .color(color)
        .family(FontFamily::Monospace)
}

// -- motion ---------------------------------------------------------------- //

/// 0 → 1 → 0 over `period` seconds, smooth at both ends.
pub fn breath(ctx: &egui::Context) -> f32 {
    let time = ctx.input(|input| input.time) as f32;
    let phase = (time / BREATH) * std::f32::consts::TAU;
    0.5 - 0.5 * phase.cos()
}

pub fn ease(ctx: &egui::Context, id: impl std::hash::Hash, open: bool) -> f32 {
    ctx.animate_bool_with_time(Id::new(id), open, MED)
}

pub fn tween(ctx: &egui::Context, id: impl std::hash::Hash, target: f32) -> f32 {
    ctx.animate_value_with_time(Id::new(id), target, SLOW)
}

/// Fade a colour towards transparent without touching its hue.
pub fn alpha(color: Color32, factor: f32) -> Color32 {
    let factor = factor.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (color.a() as f32 * factor).round() as u8,
    )
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

// -- surfaces -------------------------------------------------------------- //

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
}

pub fn nested_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL_HI)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(12))
}

/// A card whose border warms up under the pointer.
pub fn card<R>(ui: &mut Ui, id: impl std::hash::Hash, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = Id::new(id);
    let hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap());
    let heat = ui.ctx().animate_bool_with_time(id, hovered, FAST);
    let stroke = mix(BORDER, BORDER_HI, heat);
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, stroke))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, add)
        .inner
}

pub fn hairline(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::ZERO,
        ui.ctx()
            .style()
            .visuals
            .widgets
            .noninteractive
            .bg_stroke
            .color,
    );
}

/// Vertical gradient, drawn as bands so it costs nothing to animate.
pub fn vertical_gradient(ui: &Ui, rect: Rect, top: Color32, bottom: Color32) {
    const BANDS: usize = 48;
    let painter = ui.painter();
    let height = rect.height() / BANDS as f32;
    for band in 0..BANDS {
        let t = band as f32 / (BANDS - 1) as f32;
        let color = mix(top, bottom, t);
        let y = rect.top() + band as f32 * height;
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), height + 1.0)),
            CornerRadius::ZERO,
            color,
        );
    }
}

/// A soft pool of light. Cheap: six concentric fills instead of a shader.
pub fn glow(ui: &Ui, centre: Pos2, radius: f32, color: Color32, strength: f32) {
    let painter = ui.painter();
    for step in (1..=6).rev() {
        let t = step as f32 / 6.0;
        let r = radius * t;
        painter.circle_filled(
            centre,
            r,
            alpha(color, strength * (1.0 - t) * 0.55),
        );
    }
}

/// A state pill: the only place saturated colour is allowed.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::new(LABEL, FontFamily::Proportional),
        color,
    );
    let size = galley.size() + Vec2::new(S3, S1);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(5),
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0_f32, alpha(color, 0.35)),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.min + Vec2::new(S3 / 2.0, S1 / 2.0), galley, color);
}

/// Label + value, right-aligned, for dense key/value blocks.
pub fn kv(ui: &mut Ui, key: &str, value: egui::RichText) {
    ui.horizontal(|ui| {
        ui.label(dim(key));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(value);
        });
    });
}

/// Empty states say what would fill them and offer the one action that does.
pub fn empty_state(ui: &mut Ui, title: &str, detail: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    ui.add_space(S5);
    ui.vertical_centered(|ui| {
        ui.label(heading(title));
        ui.add_space(S1);
        ui.label(label(detail));
        if let Some(action) = action {
            ui.add_space(S3);
            clicked = ui.button(action).clicked();
        }
    });
    ui.add_space(S5);
    clicked
}

/// A minimal bar sparkline; `values` are normalised here.
pub fn sparkline(ui: &mut Ui, values: &[f32], size: Vec2, color: Color32, reveal: f32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    if values.is_empty() {
        return;
    }
    let peak = values.iter().cloned().fold(0.0_f32, f32::max).max(1.0);
    let count = values.len().max(1);
    let slot = rect.width() / count as f32;
    let bar = (slot - 1.5).max(1.0);
    for (index, value) in values.iter().enumerate() {
        let normalised = (value / peak).clamp(0.0, 1.0) * reveal;
        let height = (rect.height() - 1.0) * normalised;
        let x = rect.left() + index as f32 * slot;
        let y = rect.bottom() - height;
        let lit = index as f32 / count as f32;
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(x, y), Vec2::new(bar, height.max(1.0))),
            CornerRadius::same(2),
            alpha(color, 0.25 + 0.65 * lit),
        );
    }
}

/// A status dot that breathes while the thing it reports is alive.
pub fn live_dot(ui: &mut Ui, alive: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    let centre = rect.center();
    if alive {
        let breath = breath(ui.ctx());
        ui.painter()
            .circle_filled(centre, 3.0 + breath * 2.5, alpha(color, 0.18));
        ui.painter().circle_filled(centre, 3.0, color);
    } else {
        ui.painter().circle_filled(centre, 3.0, alpha(color, 0.5));
    }
}

pub fn state_color(state: &str) -> Color32 {
    match state {
        "ok" | "healthy" | "replying" => OK,
        "rate_limited" | "cooling" => WARN,
        "auth_failed" | "error" => DANGER,
        _ => TEXT_MUTED,
    }
}

pub fn status_color(status: u16) -> Color32 {
    match status {
        200..=299 => OK,
        429 => WARN,
        400..=499 => DANGER,
        500..=599 => DANGER,
        _ => TEXT_MUTED,
    }
}

/// Numeric columns read better right-aligned; this is the shared helper.
pub fn number_cell(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(mono(text, color));
    });
}

/// A row that reacts to the pointer without moving anything else.
pub fn hover_row(ui: &mut Ui, id: impl std::hash::Hash, height: f32, add: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let heat = ui
        .ctx()
        .animate_bool_with_time(Id::new(id), response.hovered(), FAST);
    if heat > 0.0 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            alpha(PANEL_HI, heat * 0.9),
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(S3, S1)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child);
}

/// Thin progress bar used for the toast countdown.
pub fn progress(ui: &Ui, rect: Rect, fraction: f32, color: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(2), alpha(color, 0.18));
    let width = rect.width() * fraction.clamp(0.0, 1.0);
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(width, rect.height())),
        CornerRadius::same(2),
        color,
    );
}

/// A wedge used for the small "up/down" cues on metrics.
pub fn caret(ui: &Ui, centre: Pos2, up: bool, color: Color32) {
    let h = 4.0;
    let points = if up {
        vec![
            Pos2::new(centre.x - h, centre.y + h * 0.6),
            Pos2::new(centre.x + h, centre.y + h * 0.6),
            Pos2::new(centre.x, centre.y - h * 0.6),
        ]
    } else {
        vec![
            Pos2::new(centre.x - h, centre.y - h * 0.6),
            Pos2::new(centre.x + h, centre.y - h * 0.6),
            Pos2::new(centre.x, centre.y + h * 0.6),
        ]
    };
    ui.painter()
        .add(Shape::convex_polygon(points, color, Stroke::NONE));
}

pub fn spacer(ui: &mut Ui, height: f32) -> Response {
    ui.allocate_response(Vec2::new(0.0, height), Sense::hover())
}
