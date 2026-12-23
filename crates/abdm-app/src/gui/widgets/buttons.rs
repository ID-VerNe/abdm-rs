use egui::{Color32, CornerRadius, Response, RichText, Stroke, Vec2};

use crate::theme::{ThemePalette, CONTROL_CORNER_RADIUS, CONTROL_HEIGHT};

#[derive(Clone, Copy)]
struct ButtonStyle {
    normal_fill: Color32,
    hover_fill: Color32,
    pressed_fill: Color32,
    fg: Color32,
    border: Color32,
    hover_border: Color32,
    radius: u8,
    strong: bool,
    small: bool,
    padding: Option<Vec2>,
    min_size: Vec2,
}

/// Core button builder. Configures scoped widget visuals so egui's own
/// hover/active state selection drives the frame fill and border.
fn styled_button(ui: &mut egui::Ui, text: &str, enabled: bool, style: ButtonStyle) -> Response {
    let corner = CornerRadius::same(style.radius);
    ui.scope(|ui| {
        if let Some(padding) = style.padding {
            ui.spacing_mut().button_padding = padding;
        }
        {
            let visuals = ui.visuals_mut();
            let apply =
                |w: &mut egui::style::WidgetVisuals, fill: Color32, border: Color32, width: f32| {
                    w.weak_bg_fill = fill;
                    w.bg_fill = fill;
                    w.bg_stroke = Stroke::new(width, border);
                    w.fg_stroke = Stroke::new(1.0_f32, style.fg);
                    w.corner_radius = corner;
                };
            apply(
                &mut visuals.widgets.inactive,
                style.normal_fill,
                style.border,
                1.0_f32,
            );
            apply(
                &mut visuals.widgets.hovered,
                style.hover_fill,
                style.hover_border,
                1.5_f32,
            );
            apply(
                &mut visuals.widgets.active,
                style.pressed_fill,
                style.hover_border,
                1.5_f32,
            );
            apply(
                &mut visuals.widgets.open,
                style.normal_fill,
                style.border,
                1.0_f32,
            );
        }
        let mut rich = RichText::new(text).color(style.fg);
        if style.strong {
            rich = rich.strong();
        }
        if style.small {
            rich = rich.small();
        }
        let mut button = egui::Button::new(rich)
            .min_size(style.min_size)
            .corner_radius(corner);
        // `Button::small` skips egui's `interact_size.y` floor (28px) so compact
        // controls (status chip, pills, sidebar mini buttons) keep their own height.
        if style.small {
            button = button.small();
        }
        ui.add_enabled(enabled, button)
    })
    .inner
}

fn disabled_style(p: ThemePalette, strong: bool) -> ButtonStyle {
    ButtonStyle {
        normal_fill: p.neutral_bg,
        hover_fill: p.neutral_bg,
        pressed_fill: p.neutral_bg,
        fg: p.muted,
        border: p.border,
        hover_border: p.border,
        radius: CONTROL_CORNER_RADIUS,
        strong,
        small: false,
        padding: None,
        min_size: Vec2::new(0.0, CONTROL_HEIGHT),
    }
}

fn secondary_style(p: ThemePalette, enabled: bool) -> ButtonStyle {
    if enabled {
        ButtonStyle {
            normal_fill: p.surface,
            hover_fill: p.hover_bg,
            pressed_fill: p.selected_bg,
            fg: p.on_surface,
            border: p.control_border,
            hover_border: p.primary_variant,
            radius: CONTROL_CORNER_RADIUS,
            strong: false,
            small: false,
            padding: None,
            min_size: Vec2::new(0.0, CONTROL_HEIGHT),
        }
    } else {
        ButtonStyle {
            fg: p.muted,
            border: p.border,
            hover_border: p.border,
            ..secondary_style(p, true)
        }
    }
}

fn danger_outline_style(p: ThemePalette, enabled: bool) -> ButtonStyle {
    if enabled {
        ButtonStyle {
            normal_fill: p.surface,
            hover_fill: p.error_bg,
            pressed_fill: p.error_bg,
            fg: p.error,
            border: p.error,
            hover_border: p.error,
            radius: CONTROL_CORNER_RADIUS,
            strong: false,
            small: false,
            padding: None,
            min_size: Vec2::new(0.0, CONTROL_HEIGHT),
        }
    } else {
        ButtonStyle {
            fg: p.muted,
            border: p.border,
            hover_border: p.border,
            ..secondary_style(p, true)
        }
    }
}

/// Shared primary accent button (Start Now, Save, + Add URL, etc.).
pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool, p: ThemePalette) -> Response {
    let style = if enabled {
        ButtonStyle {
            normal_fill: p.primary,
            hover_fill: p.primary_hover,
            pressed_fill: p.primary_hover,
            fg: p.on_primary,
            border: p.primary,
            hover_border: p.primary_hover,
            radius: CONTROL_CORNER_RADIUS,
            strong: true,
            small: false,
            padding: None,
            min_size: Vec2::new(0.0, CONTROL_HEIGHT),
        }
    } else {
        disabled_style(p, true)
    };
    let resp = styled_button(ui, text, enabled, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Shared secondary outlined button (Cancel, Reset, Back, etc.).
pub fn secondary_button(ui: &mut egui::Ui, text: &str, p: ThemePalette) -> Response {
    let resp = styled_button(ui, text, true, secondary_style(p, true));
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Secondary outlined button with explicit enabled state (Apply, etc.).
pub fn secondary_button_enabled(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    p: ThemePalette,
) -> Response {
    let resp = styled_button(ui, text, enabled, secondary_style(p, enabled));
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Shared destructive filled button (Delete confirmation).
pub fn danger_button(ui: &mut egui::Ui, text: &str, p: ThemePalette) -> Response {
    let style = ButtonStyle {
        normal_fill: p.danger_fill(),
        hover_fill: p.danger_hover_fill(),
        pressed_fill: p.danger_hover_fill(),
        fg: p.on_error,
        border: p.danger_fill(),
        hover_border: p.danger_hover_fill(),
        radius: CONTROL_CORNER_RADIUS,
        strong: true,
        small: false,
        padding: None,
        min_size: Vec2::new(0.0, CONTROL_HEIGHT),
    };
    let resp = styled_button(ui, text, true, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Destructive outlined button for non-confirmation contexts (queue delete, toolbar delete).
pub fn danger_outline_button_enabled(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    p: ThemePalette,
) -> Response {
    let resp = styled_button(ui, text, enabled, danger_outline_style(p, enabled));
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Destructive outlined button that is always enabled.
pub fn danger_outline_button(ui: &mut egui::Ui, text: &str, p: ThemePalette) -> Response {
    danger_outline_button_enabled(ui, text, true, p)
}

/// Tab control for the settings dialog with a persistent accent underline.
pub fn tab_button(ui: &mut egui::Ui, label: &str, selected: bool, p: ThemePalette) -> Response {
    let base = ButtonStyle {
        radius: CONTROL_CORNER_RADIUS,
        strong: selected,
        small: false,
        padding: Some(Vec2::new(12.0, 4.0)),
        min_size: Vec2::new(0.0, CONTROL_HEIGHT),
        border: Color32::TRANSPARENT,
        hover_border: Color32::TRANSPARENT,
        ..secondary_style(p, true)
    };
    let style = if selected {
        ButtonStyle {
            normal_fill: p.selected_bg,
            hover_fill: p.selected_bg,
            pressed_fill: p.selected_bg,
            fg: p.on_surface,
            ..base
        }
    } else {
        ButtonStyle {
            normal_fill: Color32::TRANSPARENT,
            hover_fill: p.hover_bg,
            pressed_fill: p.selected_bg,
            fg: p.muted,
            ..base
        }
    };
    let resp = styled_button(ui, label, true, style);
    if selected {
        let r = resp.rect;
        let bar = egui::Rect::from_min_max(
            egui::pos2(r.left() + 10.0, r.bottom() - 3.0),
            egui::pos2(r.right() - 10.0, r.bottom() - 1.0),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(1), p.primary_variant);
    }
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    resp
}

/// Sortable table header button: full cell hit area, keyboard focusable, hover + focus states.
pub fn sort_header_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    align_right: bool,
    p: ThemePalette,
) -> Response {
    let corner = CornerRadius::same(CONTROL_CORNER_RADIUS);
    let layout = if align_right {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    let resp = ui
        .with_layout(layout, |ui| {
            let width = ui.available_width();
            ui.scope(|ui| {
                {
                    let visuals = ui.visuals_mut();
                    let idle_fg = if active { p.on_surface } else { p.muted };
                    let apply = |w: &mut egui::style::WidgetVisuals,
                                     fill: Color32,
                                     border: Color32,
                                     fg: Color32| {
                        w.weak_bg_fill = fill;
                        w.bg_fill = fill;
                        w.bg_stroke = Stroke::new(1.0_f32, border);
                        w.fg_stroke = Stroke::new(1.0_f32, fg);
                        w.corner_radius = corner;
                    };
                    apply(
                        &mut visuals.widgets.inactive,
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                        idle_fg,
                    );
                    apply(
                        &mut visuals.widgets.hovered,
                        p.hover_bg,
                        Color32::TRANSPARENT,
                        p.on_surface,
                    );
                    apply(
                        &mut visuals.widgets.active,
                        p.selected_bg,
                        Color32::TRANSPARENT,
                        p.on_surface,
                    );
                    apply(
                        &mut visuals.widgets.open,
                        p.hover_bg,
                        Color32::TRANSPARENT,
                        p.on_surface,
                    );
                }
                ui.add(
                    egui::Button::new(
                        RichText::new(label)
                            .small()
                            .strong()
                            .color(Color32::PLACEHOLDER),
                    )
                    .min_size(Vec2::new(width, 24.0))
                    .corner_radius(corner),
                )
            })
            .inner
        })
        .inner;
    paint_focus_ring(ui, &resp, corner, p);
    resp
}

/// Compact toggle chip for the status bar (global speed limit).
pub fn status_chip_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tooltip: &str,
    p: ThemePalette,
) -> Response {
    let style = ButtonStyle {
        normal_fill: if active { p.warning_bg } else { p.neutral_bg },
        hover_fill: if active { p.warning_bg } else { p.hover_bg },
        pressed_fill: p.selected_bg,
        fg: if active { p.warning } else { p.muted },
        border: if active { p.warning } else { p.control_border },
        hover_border: p.primary_variant,
        radius: CONTROL_CORNER_RADIUS,
        strong: active,
        small: true,
        padding: Some(Vec2::new(8.0, 2.0)),
        min_size: Vec2::new(0.0, 20.0),
    };
    let resp = styled_button(ui, label, true, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Compact status-bar badge with explicit semantic colors (e.g. the browser
/// bridge online/offline indicator). Shares the geometry of
/// [`status_chip_button`] so both chips on the right of the status bar render
/// at the same height.
pub fn status_badge_button(
    ui: &mut egui::Ui,
    label: &str,
    fg: Color32,
    bg: Color32,
    tooltip: &str,
    p: ThemePalette,
) -> Response {
    let hover_fill = if bg == p.neutral_bg {
        p.hover_bg
    } else {
        bg
    };
    let style = ButtonStyle {
        normal_fill: bg,
        hover_fill,
        pressed_fill: p.selected_bg,
        fg,
        border: fg.linear_multiply(0.35),
        hover_border: fg,
        radius: CONTROL_CORNER_RADIUS,
        strong: true,
        small: true,
        padding: Some(Vec2::new(8.0, 2.0)),
        min_size: Vec2::new(0.0, 20.0),
    };
    let resp = styled_button(ui, label, true, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Small square secondary icon button (search clear, etc.) with a 24px hit target.
pub fn icon_button(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    p: ThemePalette,
) -> Response {
    let style = ButtonStyle {
        padding: Some(Vec2::new(6.0, 2.0)),
        min_size: Vec2::new(24.0, 24.0),
        radius: CONTROL_CORNER_RADIUS,
        small: true,
        ..secondary_style(p, true)
    };
    let resp = styled_button(ui, glyph, true, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Compact secondary button for section headers (sidebar "+ New").
pub fn mini_button(ui: &mut egui::Ui, label: &str, tooltip: &str, p: ThemePalette) -> Response {
    let style = ButtonStyle {
        padding: Some(Vec2::new(8.0, 2.0)),
        min_size: Vec2::new(0.0, 22.0),
        radius: CONTROL_CORNER_RADIUS,
        small: true,
        ..secondary_style(p, true)
    };
    let resp = styled_button(ui, label, true, style);
    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

pub(super) fn paint_focus_ring(
    ui: &egui::Ui,
    resp: &Response,
    radius: CornerRadius,
    p: ThemePalette,
) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            resp.rect.expand(1.5),
            radius,
            Stroke::new(2.0_f32, p.focus_ring),
            egui::StrokeKind::Outside,
        );
    }
}
