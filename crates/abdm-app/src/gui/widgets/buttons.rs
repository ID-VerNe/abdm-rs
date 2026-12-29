use std::sync::Arc;

use egui::{Color32, CornerRadius, Response, RichText, Stroke, TextStyle, Vec2, WidgetText};

use crate::theme::{ThemePalette, CONTROL_CORNER_RADIUS, CONTROL_HEIGHT};

/// Wraps button/menu text in a galley whose cap-height box is vertically
/// centered inside the unchanged line box.
///
/// egui centers the full ascender/descender box, which places Segoe UI button
/// labels about 0.5-1.0px below the visual center. Measuring the real font's
/// cap midpoint and shifting only the glyphs/mesh by whole physical pixels keeps
/// the logical galley size unchanged, so button heights, padding, and layout do
/// not move.
pub fn optical_button_text(ui: &egui::Ui, text: impl Into<WidgetText>) -> WidgetText {
    // Mirror `Button::ui`'s wrap mode and available width so pre-layout does
    // not change wrapping or height behavior for unusually long labels.
    let wrap_width = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
    let galley = text
        .into()
        .into_galley(ui, None, wrap_width, TextStyle::Button);
    WidgetText::Galley(optical_galley(ui, galley))
}

/// Applies the same cap-height optical shift to an already-laid-out galley.
///
/// Only single-row, single-section text is adjusted. The logical galley rect
/// stays untouched while glyphs and their mesh move together.
pub fn optical_galley(ui: &egui::Ui, galley: Arc<egui::Galley>) -> Arc<egui::Galley> {
    let natural = &*galley;
    if natural.rows.len() != 1 || natural.job.sections.len() != 1 {
        return galley;
    }
    let Some(row) = natural.rows.first() else {
        return galley;
    };
    let Some(glyph) = row
        .glyphs
        .iter()
        .find(|g| !g.chr.is_whitespace())
        .or_else(|| row.glyphs.first())
    else {
        return galley;
    };
    let baseline = glyph.pos.y;
    let font_id = natural.job.sections[0].format.font_id.clone();
    let cap_height = ui.fonts(|fonts| {
        fonts
            .layout_no_wrap("H".to_owned(), font_id, Color32::BLACK)
            .mesh_bounds
            .height()
    });
    if !cap_height.is_finite() || cap_height <= 0.0 {
        return galley;
    }
    let cap_mid = baseline - cap_height * 0.5;
    let box_mid = natural.size().y * 0.5;
    let delta = cap_mid - box_mid;
    if !delta.is_finite() || delta.abs() <= 0.01 {
        return galley;
    }
    let ppp = if natural.pixels_per_point > 0.0 {
        natural.pixels_per_point
    } else {
        1.0
    };
    // Snap to the physical pixel grid so shifted glyph rasterization stays crisp.
    let shift = -((delta * ppp).round() / ppp);
    if shift == 0.0 {
        return galley;
    }

    let mut optical = (*galley).clone();
    for row in &mut optical.rows {
        row.rect.min.y += shift;
        row.rect.max.y += shift;
        for glyph in &mut row.glyphs {
            glyph.pos.y += shift;
        }
        for vertex in &mut row.visuals.mesh.vertices {
            vertex.pos.y += shift;
        }
        if row.visuals.mesh_bounds.is_positive() {
            row.visuals.mesh_bounds.min.y += shift;
            row.visuals.mesh_bounds.max.y += shift;
        }
    }
    if optical.mesh_bounds.is_positive() {
        optical.mesh_bounds.min.y += shift;
        optical.mesh_bounds.max.y += shift;
    }
    Arc::new(optical)
}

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
            // Mirror `Button::small()`, which forces `TextStyle::Body`; the
            // optical galley is pre-laid-out so that override must happen here.
            rich = rich.text_style(TextStyle::Body);
        }
        let label = optical_button_text(ui, rich);
        let mut button = egui::Button::new(label)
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

/// Shared primary accent button (Start Now, Save, Add URL, etc.).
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
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), p.primary_variant);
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
                let label = optical_button_text(
                    ui,
                    RichText::new(label)
                        .small()
                        .strong()
                        .color(Color32::PLACEHOLDER),
                );
                ui.add(
                    egui::Button::new(label)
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
    let hover_fill = if bg == p.neutral_bg { p.hover_bg } else { bg };
    let style = ButtonStyle {
        normal_fill: bg,
        hover_fill,
        pressed_fill: p.selected_bg,
        fg,
        border: fg,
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

/// Small compact secondary action button (search clear, etc.) with a 24px hit target.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, tooltip: &str, p: ThemePalette) -> Response {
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

/// Fixed-size square action button for sidebar rows ("more actions").
///
/// The 24x24 footprint is independent of font metrics so every row's action
/// column lines up exactly, and the three-dot glyph is painted directly
/// instead of relying on `U+22EF` ("⋯"), which Segoe UI and Microsoft YaHei
/// lack (it rendered as a missing-glyph box).
pub fn sidebar_menu_button(ui: &mut egui::Ui, tooltip: &str, p: ThemePalette) -> Response {
    const SIZE: f32 = 24.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SIZE), egui::Sense::click());
    let radius = CornerRadius::same(CONTROL_CORNER_RADIUS);
    let pressed = resp.is_pointer_button_down_on();
    let fill = if pressed {
        p.selected_bg
    } else if resp.hovered() {
        p.hover_bg
    } else {
        p.surface
    };
    let border = if resp.hovered() || resp.has_focus() || pressed {
        Stroke::new(1.5_f32, p.primary_variant)
    } else {
        Stroke::new(1.0_f32, p.control_border)
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter()
        .rect_stroke(rect, radius, border, egui::StrokeKind::Inside);
    let center = rect.center();
    for dx in [-4.5_f32, 0.0, 4.5] {
        ui.painter()
            .circle_filled(center + Vec2::new(dx, 0.0), 1.25, p.on_surface);
    }
    paint_focus_ring(ui, &resp, radius, p);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Compact secondary button for section headers (sidebar "New").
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

pub fn paint_focus_ring(ui: &egui::Ui, resp: &Response, radius: CornerRadius, p: ThemePalette) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            resp.rect.expand(1.5),
            radius,
            Stroke::new(2.0_f32, p.focus_ring),
            egui::StrokeKind::Outside,
        );
    }
}

#[cfg(test)]
mod tests {
    use egui::TextWrapMode;

    use super::*;

    fn cap_midpoint(ui: &egui::Ui, galley: &egui::Galley) -> f32 {
        let glyph = galley.rows[0]
            .glyphs
            .iter()
            .find(|g| !g.chr.is_whitespace())
            .expect("button label should have a glyph");
        let font_id = galley.job.sections[0].format.font_id.clone();
        let cap_height = ui.fonts(|fonts| {
            fonts
                .layout_no_wrap("H".to_owned(), font_id, Color32::BLACK)
                .mesh_bounds
                .height()
        });
        glyph.pos.y - cap_height * 0.5
    }

    #[test]
    fn optical_button_text_centers_cap_box_without_changing_layout_size() {
        let mut checked = 0;
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            crate::theme::configure_windows_fonts(&ctx);
            let _ = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Dark);
            ctx.set_pixels_per_point(ppp);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for rich in [
                        RichText::new("Save"),
                        RichText::new("Settings"),
                        RichText::new("Add URL"),
                        RichText::new("保存"),
                        RichText::new("Settings").small(),
                        RichText::new("Total").monospace(),
                    ] {
                        let expected_text = rich.text().to_owned();
                        let natural = WidgetText::from(rich.clone()).into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Button,
                        );
                        let optical = optical_button_text(ui, rich);
                        assert_eq!(optical.text(), expected_text);

                        let galley = optical.into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Button,
                        );
                        assert_eq!(
                            galley.size(),
                            natural.size(),
                            "optical adjustment must preserve button text layout size"
                        );
                        let residual = (cap_midpoint(ui, &galley) - galley.size().y * 0.5).abs();
                        assert!(
                            residual <= 0.5 + 1e-3,
                            "ppp={ppp} text={expected_text:?} residual={residual}"
                        );
                        checked += 1;
                    }
                });
            });
        }
        assert_eq!(checked, 24);
    }

    #[test]
    fn optical_button_text_leaves_multiline_and_empty_labels_unchanged() {
        let ctx = egui::Context::default();
        let _ = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Dark);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for label in ["", "Line one\nLine two"] {
                    let natural = WidgetText::from(label).into_galley(
                        ui,
                        Some(TextWrapMode::Extend),
                        f32::INFINITY,
                        TextStyle::Button,
                    );
                    let optical = optical_button_text(ui, label).into_galley(
                        ui,
                        Some(TextWrapMode::Extend),
                        f32::INFINITY,
                        TextStyle::Button,
                    );
                    assert_eq!(optical.text(), label);
                    assert_eq!(optical.size(), natural.size());
                    assert_eq!(optical.rows, natural.rows);
                }
            });
        });
    }

    #[test]
    fn optical_button_text_preserves_raw_and_styled_button_heights() {
        let ctx = egui::Context::default();
        crate::theme::configure_windows_fonts(&ctx);
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Dark);
        ctx.set_pixels_per_point(1.0);
        let mut heights = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let raw = ui.button("Raw");
                let raw_optical = ui.button(optical_button_text(ui, "Raw"));
                heights.push(("raw", raw.rect.height()));
                assert_eq!(raw_optical.rect.size(), raw.rect.size());

                let plain = ui.add(
                    egui::Button::new(RichText::new("Save").text_style(TextStyle::Body))
                        .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                );
                heights.push(("primary", primary_button(ui, "Save", true, p).rect.height()));
                assert_eq!(heights.last().unwrap().1, plain.rect.height());

                let small = ui.add(
                    egui::Button::new(RichText::new("不限速").text_style(TextStyle::Body))
                        .small()
                        .min_size(Vec2::new(0.0, 20.0)),
                );
                heights.push((
                    "chip",
                    status_chip_button(ui, "不限速", true, "tip", p)
                        .rect
                        .height(),
                ));
                assert_eq!(heights.last().unwrap().1, small.rect.height());
            });
        });
        assert_eq!(
            heights[0].1, heights[1].1,
            "raw and primary buttons keep matching heights"
        );
        assert_eq!(heights[2].1, 20.0, "compact chip keeps its 20px height");
    }

    #[test]
    fn rendered_buttons_center_cap_box_inside_button_rect() {
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            crate::theme::configure_windows_fonts(&ctx);
            let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Dark);
            ctx.set_pixels_per_point(ppp);
            let mut rects: Vec<(&str, egui::Rect)> = Vec::new();
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rects.push(("primary", primary_button(ui, "Save", true, p).rect));
                    rects.push(("secondary", secondary_button(ui, "Cancel", p).rect));
                    rects.push(("tab", tab_button(ui, "General", true, p).rect));
                    rects.push((
                        "chip",
                        status_chip_button(ui, "限速：不限速", true, "tip", p).rect,
                    ));
                    rects.push(("mini", mini_button(ui, "New", "tip", p).rect));
                    rects.push(("icon", icon_button(ui, "Clear", "tip", p).rect));
                    rects.push(("sort", sort_header_button(ui, "Size", true, false, p).rect));
                    rects.push((
                        "raw",
                        ui.add(egui::Button::new(optical_button_text(ui, "Raw")))
                            .rect,
                    ));
                });
            });
            let texts: Vec<&egui::epaint::TextShape> = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), rects.len(), "ppp={ppp} button text shapes");
            for ((name, rect), text) in rects.iter().zip(texts) {
                let galley = &text.galley;
                let glyph = galley.rows[0]
                    .glyphs
                    .iter()
                    .find(|g| !g.chr.is_whitespace())
                    .expect("button label should have a glyph");
                let font_id = galley.job.sections[0].format.font_id.clone();
                let cap_height = ctx.fonts(|fonts| {
                    fonts
                        .layout_no_wrap("H".to_owned(), font_id, Color32::BLACK)
                        .mesh_bounds
                        .height()
                });
                let cap_mid = text.pos.y + glyph.pos.y - cap_height * 0.5;
                let residual = (cap_mid - rect.center().y).abs();
                assert!(
                    residual <= 0.5 + 1e-3,
                    "ppp={ppp} button={name} cap residual={residual} rect={rect:?}"
                );
            }
        }
    }
}
