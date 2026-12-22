use std::path::Path;
use std::time::Duration;

use abdm_core::{AppSettings, DownloadId, DownloadJobStatus, PartDownloadStatus, ProxyData};
use abdm_engine::{HttpClientConfig, UiPart};
use egui::{Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, Vec2};

use crate::theme::ThemePalette;
use crate::view_model::{RowStatusKind, SidebarFilter};

pub enum RowAction {
    Select(DownloadId),
    OpenProgress(DownloadId),
    Resume(DownloadId),
    Pause(DownloadId),
    OpenFile(std::path::PathBuf),
    OpenFolder(std::path::PathBuf),
    CopyLink(String),
    Reset(DownloadId),
    AskDelete(DownloadId, String, bool),
}

/// Shared primary accent button (Start Now, Save, + Add URL, etc.).
pub fn primary_button(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    p: ThemePalette,
) -> egui::Response {
    let (fill, fg) = if enabled {
        (p.primary, p.on_primary)
    } else {
        (p.neutral_bg, p.muted)
    };
    let btn = egui::Button::new(RichText::new(text).strong().color(fg))
        .fill(fill)
        .stroke(if enabled {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.border)
        })
        .min_size(Vec2::new(0.0, 28.0))
        .corner_radius(CornerRadius::same(6));
    let resp = ui.add_enabled(enabled, btn);
    if enabled && resp.hovered() {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(6),
            Stroke::new(1.5_f32, p.primary_variant),
            egui::StrokeKind::Inside,
        );
    }
    paint_focus_ring(ui, &resp, CornerRadius::same(6), p);
    resp
}

/// Shared secondary outlined button (Cancel, Reset, Back, etc.).
pub fn secondary_button(ui: &mut egui::Ui, text: &str, p: ThemePalette) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).color(p.on_surface))
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .min_size(Vec2::new(0.0, 28.0))
        .corner_radius(CornerRadius::same(6));
    let resp = ui.add(btn);
    paint_focus_ring(ui, &resp, CornerRadius::same(6), p);
    resp
}

/// Secondary outlined button with explicit enabled state (Apply, etc.).
pub fn secondary_button_enabled(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    p: ThemePalette,
) -> egui::Response {
    let fg = if enabled { p.on_surface } else { p.muted };
    let btn = egui::Button::new(RichText::new(text).color(fg))
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .min_size(Vec2::new(0.0, 28.0))
        .corner_radius(CornerRadius::same(6));
    let resp = ui.add_enabled(enabled, btn);
    if enabled {
        paint_focus_ring(ui, &resp, CornerRadius::same(6), p);
    }
    resp
}

/// Shared destructive button (Delete confirmation).
pub fn danger_button(ui: &mut egui::Ui, text: &str, p: ThemePalette) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).strong().color(p.on_error))
        .fill(p.danger_fill())
        .stroke(Stroke::NONE)
        .min_size(Vec2::new(0.0, 28.0))
        .corner_radius(CornerRadius::same(6));
    let resp = ui.add(btn);
    if resp.hovered() {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(6),
            Stroke::new(1.5_f32, p.danger_hover_fill()),
            egui::StrokeKind::Inside,
        );
    }
    paint_focus_ring(ui, &resp, CornerRadius::same(6), p);
    resp
}

/// Rounded pill toggle button for compact toolbar controls (Bridge status, Theme, Language).
pub fn pill_button(
    ui: &mut egui::Ui,
    label: &str,
    fg: Color32,
    bg: Color32,
    tooltip: &str,
) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).small().strong().color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.35)))
        .min_size(Vec2::new(0.0, 26.0))
        .corner_radius(CornerRadius::same(13));
    let resp = ui.add(btn);
    paint_focus_ring(ui, &resp, CornerRadius::same(13), theme_from_ui(ui));
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Elevated card/section container frame with subtle border and comfortable padding.
pub fn card_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_elevated)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

/// Crisp section heading with a subtle bottom hairline divider.
pub fn section_heading(ui: &mut egui::Ui, title: &str, p: ThemePalette) {
    ui.label(RichText::new(title).strong().small().color(p.muted));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, p.divider);
    ui.add_space(4.0);
}

/// Persistent inline status banner for unsaved changes, warnings, or errors.
pub fn inline_banner(
    ui: &mut egui::Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
    border: Color32,
) {
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(fg));
        });
}

/// Consistent accessible inline form validation error text with warning glyph.
pub fn form_error_label(ui: &mut egui::Ui, msg: &str, p: ThemePalette) {
    ui.label(RichText::new(format!("⚠ {msg}")).small().color(p.error));
}

/// Centered empty-state panel with icon glyph, title, concise subtitle, and optional CTA.
/// Returns `true` when the primary CTA button is clicked.
pub fn empty_state(
    ui: &mut egui::Ui,
    icon_glyph: &str,
    title: &str,
    subtitle: &str,
    cta_label: Option<&str>,
    p: ThemePalette,
) -> bool {
    let mut clicked = false;
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            if !icon_glyph.is_empty() {
                ui.label(RichText::new(icon_glyph).size(32.0).color(p.muted));
                ui.add_space(6.0);
            }
            ui.label(
                RichText::new(title)
                    .heading()
                    .strong()
                    .color(p.on_background),
            );
            ui.add_space(4.0);
            ui.label(RichText::new(subtitle).color(p.muted));
            if let Some(cta) = cta_label {
                ui.add_space(12.0);
                if primary_button(ui, cta, true, p).clicked() {
                    clicked = true;
                }
            }
        });
    });
    clicked
}

/// Flat pill progress bar with optional overlaid label using tabular digits.
pub fn progress_bar(
    ui: &mut egui::Ui,
    fraction: f32,
    color: Color32,
    height: f32,
    label: Option<&str>,
    p: ThemePalette,
) -> egui::Response {
    let clamped = fraction.clamp(0.0, 1.0);
    let h = height.max(6.0);
    let desired = Vec2::new(ui.available_width().max(48.0), h);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let radius = CornerRadius::same((h / 2.0).round().clamp(3.0, 10.0) as u8);

    ui.painter().rect_filled(rect, radius, p.neutral_bg);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, p.divider),
        egui::StrokeKind::Inside,
    );

    if clamped > 0.0 {
        let fill_w = (rect.width() * clamped).max(h.min(rect.width()));
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        ui.painter().rect_filled(fill_rect, radius, color);

        if let Some(text) = label {
            let font = FontId::monospace(11.0);
            // Draw base text in high-contrast surface foreground, then overlay clipped
            // contrasting text inside the filled segment so mid-bar splits stay readable.
            ui.painter()
                .text(rect.center(), Align2::CENTER_CENTER, text, font.clone(), p.on_surface);
            let on_fill = if crate::theme::contrast_ratio(Color32::WHITE, color)
                >= crate::theme::contrast_ratio(Color32::from_rgb(0x18, 0x20, 0x2C), color)
            {
                Color32::WHITE
            } else {
                Color32::from_rgb(0x18, 0x20, 0x2C)
            };
            ui.painter().with_clip_rect(fill_rect).text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                on_fill,
            );
        }
    } else if let Some(text) = label {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::monospace(11.0),
            p.on_surface,
        );
    }
    resp
}

/// Single-line path input paired with a native `rfd` folder picker button.
pub fn folder_picker_row_labeled(
    ui: &mut egui::Ui,
    path: &mut String,
    text_width: f32,
    button_label: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui
            .add(egui::TextEdit::singleline(path).desired_width(text_width))
            .changed()
        {
            changed = true;
        }
        if secondary_button(ui, button_label, theme_from_ui(ui)).clicked() {
            let mut dialog = rfd::FileDialog::new();
            let current = Path::new(path.as_str());
            if current.is_dir() {
                dialog = dialog.set_directory(current);
            }
            if let Some(dir) = dialog.pick_folder() {
                *path = dir.to_string_lossy().into_owned();
                changed = true;
            }
        }
    });
    changed
}

/// Shared tinted pill status badge used in Browser Integration & Windows settings tabs.
/// Uses both symbol and text (never color alone).
pub fn status_badge(
    ui: &mut egui::Ui,
    active: bool,
    active_text: &str,
    inactive_text: &str,
    p: ThemePalette,
) {
    let (dot, txt, fg, bg) = if active {
        ("●", active_text, p.success, p.success_bg)
    } else {
        ("○", inactive_text, p.muted, p.neutral_bg)
    };
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.32)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{dot} {txt}")).small().strong().color(fg));
        });
}

/// Compact tinted status pill for table rows using semantic badge foreground + background pairs.
pub fn status_pill(ui: &mut egui::Ui, label: &str, kind: RowStatusKind, p: ThemePalette) {
    let (fg, bg) = status_badge_colors(kind, p);
    let glyph = status_glyph(kind);
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.28)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{glyph} {label}")).small().color(fg));
        });
}

/// Shared selectable item for the left sidebar with a clear "you are here" left accent bar.
pub fn sidebar_item(
    ui: &mut egui::Ui,
    active: &mut SidebarFilter,
    target: SidebarFilter,
    label: &str,
    p: ThemePalette,
) -> egui::Response {
    let selected = *active == target;
    let desired = Vec2::new(ui.available_width().max(80.0), 30.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    let fill = if selected {
        p.selected_bg
    } else if resp.hovered() {
        p.hover_bg
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    }

    if selected {
        let bar = Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, rect.top() + 6.0),
            Vec2::new(3.0, rect.height() - 12.0),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), p.primary_variant);
    }

    let text_color = if selected || resp.hovered() {
        p.on_surface
    } else {
        p.on_background
    };
    let font_size = if selected { 13.5 } else { 13.0 };
    ui.painter().text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(font_size),
        text_color,
    );

    paint_focus_ring(ui, &resp, CornerRadius::same(6), p);

    if resp.clicked() {
        *active = target;
    }
    resp
}

/// Renders segmented per-connection download progress matching Kotlin `RenderParts`.
pub fn render_segmented_part_bar_labeled(
    ui: &mut egui::Ui,
    parts: &[UiPart],
    empty_label: &str,
    p: ThemePalette,
) {
    let desired = Vec2::new(ui.available_width().max(120.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let radius = CornerRadius::same(6);

    ui.painter().rect_filled(rect, radius, p.neutral_bg);

    if parts.is_empty() {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            empty_label,
            FontId::proportional(11.5),
            p.muted,
        );
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );
        return;
    }

    let mut sorted: Vec<&UiPart> = parts.iter().collect();
    sorted.sort_by_key(|part| part.id);
    let total_space: f32 = sorted.iter().map(|pt| pt.part_space.max(0.0)).sum();
    let equal_fallback = total_space <= 0.0;

    let inner = rect.shrink(1.0);
    let clip_painter = ui.painter().with_clip_rect(inner);
    let mut x = inner.left();
    let mut hovered_info: Option<String> = None;
    let pointer_pos = resp.hover_pos();

    for (idx, part) in sorted.iter().enumerate() {
        let weight = if equal_fallback {
            1.0 / sorted.len() as f32
        } else {
            part.part_space.max(0.0) / total_space
        };
        let is_last = idx + 1 == sorted.len();
        let seg_w = if is_last {
            (inner.right() - x).max(1.0)
        } else {
            (inner.width() * weight).max(1.0)
        };
        let seg_rect = Rect::from_min_size(egui::pos2(x, inner.top()), Vec2::new(seg_w, inner.height()));
        let pct = part.percent.unwrap_or(0).clamp(0, 100);
        let prog = pct as f32 / 100.0;
        let col = match part.status {
            PartDownloadStatus::Completed => p.info,
            PartDownloadStatus::ReceivingData => p.success,
            PartDownloadStatus::Connecting => p.warning,
            PartDownloadStatus::Canceled { .. } => p.error,
            PartDownloadStatus::Idle => p.info.linear_multiply(0.28),
        };
        if prog > 0.0 {
            let fill = Rect::from_min_size(
                seg_rect.min,
                Vec2::new((seg_rect.width() * prog).max(1.0), seg_rect.height()),
            );
            clip_painter.rect_filled(fill, CornerRadius::same(2), col);
        }
        if !is_last {
            clip_painter.line_segment(
                [seg_rect.right_top(), seg_rect.right_bottom()],
                Stroke::new(1.0_f32, p.background.linear_multiply(0.7)),
            );
        }
        if let Some(pos) = pointer_pos {
            if seg_rect.contains(pos) {
                hovered_info = Some(format!("#{} · {pct}%", part.id));
            }
        }
        x += seg_w;
    }

    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );

    if let Some(info) = hovered_info {
        resp.on_hover_text(info);
    }
}

pub fn map_job_status(
    status: &DownloadJobStatus,
    is_waiting: bool,
    got_progress: bool,
) -> RowStatusKind {
    if is_waiting {
        return RowStatusKind::Waiting;
    }
    match status {
        DownloadJobStatus::Downloading => RowStatusKind::Downloading,
        DownloadJobStatus::Resuming => RowStatusKind::Resuming,
        DownloadJobStatus::PreparingFile { .. } => RowStatusKind::Preparing,
        DownloadJobStatus::Retrying { .. } => RowStatusKind::Retrying,
        DownloadJobStatus::Canceled { is_normal, .. } => {
            if *is_normal {
                if got_progress {
                    RowStatusKind::Paused
                } else {
                    RowStatusKind::Added
                }
            } else {
                RowStatusKind::Error
            }
        }
        DownloadJobStatus::Idle => {
            if got_progress {
                RowStatusKind::Paused
            } else {
                RowStatusKind::Added
            }
        }
        DownloadJobStatus::Finished => RowStatusKind::Finished,
    }
}

/// Accessible semantic foreground color for a download row status.
pub fn status_color(kind: RowStatusKind, p: ThemePalette) -> Color32 {
    status_badge_colors(kind, p).0
}

/// Returns `(foreground, background)` WCAG-AA pairs for semantic status badges.
pub fn status_badge_colors(kind: RowStatusKind, p: ThemePalette) -> (Color32, Color32) {
    match kind {
        RowStatusKind::Downloading | RowStatusKind::Resuming | RowStatusKind::Preparing => {
            (p.info, p.info_bg)
        }
        RowStatusKind::Retrying | RowStatusKind::Error => (p.error, p.error_bg),
        RowStatusKind::Waiting | RowStatusKind::Paused => (p.warning, p.warning_bg),
        RowStatusKind::Added => (p.muted, p.neutral_bg),
        RowStatusKind::Finished => (p.success, p.success_bg),
    }
}

fn status_glyph(kind: RowStatusKind) -> &'static str {
    match kind {
        RowStatusKind::Downloading | RowStatusKind::Resuming => "↓",
        RowStatusKind::Preparing => "…",
        RowStatusKind::Retrying => "↻",
        RowStatusKind::Waiting => "◷",
        RowStatusKind::Paused => "⏸",
        RowStatusKind::Added => "○",
        RowStatusKind::Error => "!",
        RowStatusKind::Finished => "✓",
    }
}

fn paint_focus_ring(
    ui: &egui::Ui,
    resp: &egui::Response,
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

fn theme_from_ui(ui: &egui::Ui) -> ThemePalette {
    let kind = if ui.visuals().dark_mode {
        crate::theme::AppThemeKind::Dark
    } else {
        crate::theme::AppThemeKind::Light
    };
    ThemePalette::for_kind(kind)
}

pub fn build_http_config(settings: &AppSettings, proxy: &ProxyData) -> HttpClientConfig {
    let ua = settings.user_agent.trim();
    HttpClientConfig {
        connect_timeout: Duration::from_secs(settings.request_timeout_secs.max(5)),
        read_timeout: Duration::from_secs(settings.request_timeout_secs.max(10).saturating_mul(2)),
        user_agent: (!ua.is_empty()).then(|| ua.to_string()),
        proxy_strategy: proxy.to_strategy(),
        enable_cookies: true,
        max_redirects: 10,
        danger_accept_invalid_certs: settings.ignore_ssl_certificates,
    }
}
