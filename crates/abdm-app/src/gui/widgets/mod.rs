mod buttons;
mod disclosure;
mod menus;
mod modal;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use abdm_core::{
    expand_path_vars, normalize_portable_path, AppSettings, DownloadId, DownloadJobStatus,
    PartDownloadStatus, ProxyData,
};
use abdm_engine::{HttpClientConfig, UiPart};
use egui::{Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, Vec2};

use crate::i18n::Strings;
use crate::theme::{ThemePalette, CONTROL_CORNER_RADIUS, CONTROL_HEIGHT};
use crate::view_model::{RowStatusKind, SidebarFilter};

pub use buttons::*;
pub use disclosure::{
    dismiss_active_disclosure_on_escape, focus_hover_disclosure, focus_hover_disclosure_ctx,
};
pub use menus::{
    render_category_action_menu, render_download_row_menu, render_queue_action_menu,
    CategoryMenuAction, QueueMenuAction, RowMenuContext,
};
#[cfg(test)]
pub use menus::{resolve_queue_move_targets, should_show_reset_action};
pub use modal::{show_modal_window, ModalFocusHost, ModalWindowConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectGesture {
    #[default]
    Replace,
    Toggle,
    Range,
    RangeToggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowAction {
    Select(DownloadId, SelectGesture),
    OpenProgress(DownloadId),
    EditDownload(DownloadId),
    Resume(DownloadId),
    Pause(DownloadId),
    OpenFile(std::path::PathBuf),
    OpenFolder(std::path::PathBuf),
    VerifyChecksum(Vec<DownloadId>),
    CopyLink(String),
    Reset(DownloadId),
    AskReset(DownloadId, String),
    AskDelete(DownloadId, String, bool),
    MoveInQueue(i64, Vec<DownloadId>, isize),
}

/// Elevated card/section container frame with subtle border and comfortable padding.
pub fn card_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_elevated)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(CONTROL_CORNER_RADIUS))
        .inner_margin(Margin::same(12))
}

/// Crisp section heading with a subtle bottom hairline divider.
/// English headings are rendered uppercase for a consistent hierarchy.
pub fn section_heading(ui: &mut egui::Ui, title: &str, p: ThemePalette) {
    ui.label(
        RichText::new(title.to_uppercase())
            .strong()
            .small()
            .color(p.muted),
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, p.divider);
    ui.add_space(4.0);
}

/// Pinned bottom action bar shared by standalone dialogs: an elevated surface
/// strip separated from the scrollable body by a hairline divider.
pub fn dialog_footer_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE.fill(p.surface).inner_margin(Margin {
        left: 14,
        right: 14,
        top: 0,
        bottom: 10,
    })
}

/// Top hairline divider for [`dialog_footer_frame`]; call once at the top of
/// the footer UI before laying out the action buttons.
pub fn dialog_footer_divider(ui: &mut egui::Ui, p: ThemePalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, p.divider);
    ui.add_space(10.0);
}

/// Persistent inline status banner for unsaved changes, warnings, or errors.
pub fn inline_banner(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32, border: Color32) {
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(CONTROL_CORNER_RADIUS))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).color(fg)).wrap());
        });
}

/// Consistent accessible inline form validation error text.
pub fn form_error_label(ui: &mut egui::Ui, msg: &str, p: ThemePalette) {
    ui.label(RichText::new(msg).small().color(p.error));
}

/// Centered empty-state panel with title, concise subtitle, and optional CTA.
/// Returns `true` when the primary CTA button is clicked.
pub fn empty_state(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    cta_label: Option<&str>,
    p: ThemePalette,
) -> bool {
    let mut clicked = false;
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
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
    let radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    ui.painter().rect_filled(rect, radius, p.neutral_bg);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, p.control_border),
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
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                font.clone(),
                p.on_surface,
            );
            let on_fill = p.readable_on(color);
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
    p: ThemePalette,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui
            .add(egui::TextEdit::singleline(path).desired_width(text_width))
            .changed()
        {
            changed = true;
        }
        if secondary_button(ui, button_label, p).clicked() {
            let mut dialog = rfd::FileDialog::new();
            let expanded = expand_path_vars(path);
            let current = Path::new(expanded.as_str());
            if current.is_dir() {
                dialog = dialog.set_directory(current);
            }
            if let Some(dir) = dialog.pick_folder() {
                *path = normalize_portable_path(&dir.to_string_lossy());
                changed = true;
            }
        }
    });
    changed
}

/// Shared tinted pill status badge used in Browser Integration & Windows settings tabs.
/// Uses plain-text status text plus tinted background and matches the standard
/// control height/radius so it aligns with neighboring buttons.
pub fn status_badge(
    ui: &mut egui::Ui,
    active: bool,
    active_text: &str,
    inactive_text: &str,
    p: ThemePalette,
) -> egui::Response {
    let (txt, fg, bg) = if active {
        (active_text, p.success, p.success_bg)
    } else {
        (inactive_text, p.muted, p.neutral_bg)
    };
    let galley = optical_button_text(
        ui,
        RichText::new(txt)
            .font(FontId::proportional(11.5))
            .color(fg),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let radius = CornerRadius::same(CONTROL_CORNER_RADIUS);
    let size = Vec2::new(galley.size().x + 18.0, CONTROL_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::focusable_noninteractive());
    ui.painter().rect_filled(rect, radius, bg);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, fg.linear_multiply(0.32)),
        egui::StrokeKind::Inside,
    );
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, fg);
    paint_focus_ring(ui, &response, radius, p);
    response
}

/// Compact tinted status pill for table rows using semantic badge foreground + background pairs.
pub fn status_pill(ui: &mut egui::Ui, label: &str, kind: RowStatusKind, p: ThemePalette) {
    let (fg, bg) = status_badge_colors(kind, p);
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.28)))
        .corner_radius(CornerRadius::same(CONTROL_CORNER_RADIUS))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(fg));
        });
}

/// Layouts `text` on a single line, truncating with an ellipsis when it exceeds `max_width`.
/// Returns the laid-out galley and whether truncation occurred.
pub fn fit_text_with_ellipsis(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> (Arc<egui::Galley>, bool) {
    let full = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), color));
    if full.size().x <= max_width {
        return (full, false);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let measured = ui
            .fonts(|f| f.layout_no_wrap(candidate, font.clone(), color))
            .size()
            .x;
        if measured <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut truncated: String = chars[..lo].iter().collect();
    truncated.push('…');
    let galley = ui.fonts(|f| f.layout_no_wrap(truncated, font, color));
    (galley, true)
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
        ui.painter()
            .rect_filled(rect, CornerRadius::same(CONTROL_CORNER_RADIUS), fill);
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
    let max_text_w = (rect.width() - 22.0).max(24.0);
    let (galley, truncated) = fit_text_with_ellipsis(
        ui,
        label,
        FontId::proportional(13.5),
        text_color,
        max_text_w,
    );
    let galley = optical_galley(ui, galley);
    let text_pos = egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, text_color);

    paint_focus_ring(ui, &resp, CornerRadius::same(CONTROL_CORNER_RADIUS), p);

    if resp.clicked() {
        *active = target;
    }
    if truncated {
        focus_hover_disclosure(ui, &resp, label, p);
    }
    resp
}

/// Returns the localized state name for a download segment status.
pub fn segment_status_label(status: &PartDownloadStatus, s: &Strings) -> &'static str {
    match status {
        PartDownloadStatus::Completed => s.progress.segment_completed,
        PartDownloadStatus::ReceivingData => s.progress.segment_receiving,
        PartDownloadStatus::Connecting => s.progress.segment_connecting,
        PartDownloadStatus::Canceled { .. } => s.progress.segment_canceled,
        PartDownloadStatus::Idle => s.progress.segment_idle,
    }
}

/// Formats the localized tooltip text for a single download segment (`#{id}, {status}, {pct}%`).
pub fn format_segment_tooltip(part: &UiPart, s: &Strings) -> String {
    let pct = part.percent.unwrap_or(0).clamp(0, 100);
    let status = segment_status_label(&part.status, s);
    format!("#{}, {status}, {pct}%", part.id)
}

/// Computes non-zero `(color, localized_label, count)` entries for the segment legend.
pub fn segment_legend_entries(
    parts: &[UiPart],
    s: &Strings,
    p: ThemePalette,
) -> Vec<(Color32, &'static str, usize)> {
    let mut completed = 0usize;
    let mut receiving = 0usize;
    let mut connecting = 0usize;
    let mut canceled = 0usize;
    let mut idle = 0usize;
    for part in parts {
        match part.status {
            PartDownloadStatus::Completed => completed += 1,
            PartDownloadStatus::ReceivingData => receiving += 1,
            PartDownloadStatus::Connecting => connecting += 1,
            PartDownloadStatus::Canceled { .. } => canceled += 1,
            PartDownloadStatus::Idle => idle += 1,
        }
    }
    let candidates = [
        (p.info, s.progress.segment_completed, completed),
        (p.success, s.progress.segment_receiving, receiving),
        (p.warning, s.progress.segment_connecting, connecting),
        (p.error, s.progress.segment_canceled, canceled),
        (p.muted, s.progress.segment_idle, idle),
    ];
    candidates
        .into_iter()
        .filter(|(_, _, count)| *count > 0)
        .collect()
}

/// Renders segmented per-connection download progress matching Kotlin `RenderParts`,
/// paired with a localized text legend and focus/hover-accessible segment details.
pub fn render_segmented_part_bar_labeled(
    ui: &mut egui::Ui,
    parts: &[UiPart],
    s: &Strings,
    p: ThemePalette,
) {
    let desired = Vec2::new(ui.available_width().max(120.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::focusable_noninteractive());
    let radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    ui.painter().rect_filled(rect, radius, p.neutral_bg);

    if parts.is_empty() {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            s.progress.no_segments,
            FontId::proportional(11.5),
            p.muted,
        );
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, p.control_border),
            egui::StrokeKind::Inside,
        );
        paint_focus_ring(ui, &resp, radius, p);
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
        let seg_rect =
            Rect::from_min_size(egui::pos2(x, inner.top()), Vec2::new(seg_w, inner.height()));
        let pct = part.percent.unwrap_or(0).clamp(0, 100);
        let prog = pct as f32 / 100.0;
        let col = match part.status {
            PartDownloadStatus::Completed => p.info,
            PartDownloadStatus::ReceivingData => p.success,
            PartDownloadStatus::Connecting => p.warning,
            PartDownloadStatus::Canceled { .. } => p.error,
            PartDownloadStatus::Idle => p.muted,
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
                hovered_info = Some(format_segment_tooltip(part, s));
            }
        }
        x += seg_w;
    }

    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, p.control_border),
        egui::StrokeKind::Inside,
    );
    paint_focus_ring(ui, &resp, radius, p);

    let disclosure_text = if let Some(info) = hovered_info {
        info
    } else if resp.has_focus() {
        sorted
            .iter()
            .map(|part| format_segment_tooltip(part, s))
            .collect::<Vec<_>>()
            .join("  •  ")
    } else {
        String::new()
    };
    if !disclosure_text.is_empty() {
        focus_hover_disclosure(ui, &resp, &disclosure_text, p);
    }

    let legend = segment_legend_entries(parts, s, p);
    if !legend.is_empty() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (color, label, count) in legend {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (swatch, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter()
                        .rect_filled(swatch, CornerRadius::same(2), color);
                    ui.painter().rect_stroke(
                        swatch,
                        CornerRadius::same(2),
                        Stroke::new(0.75_f32, p.control_border),
                        egui::StrokeKind::Inside,
                    );
                    ui.label(
                        RichText::new(format!("{label} ({count})"))
                            .small()
                            .color(p.on_surface),
                    );
                });
            }
        });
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

/// Maximum centered-dialog footprint for a screen rectangle (keeps dialogs inside the viewport).
pub fn dialog_screen_limit_for(screen: Rect) -> Vec2 {
    Vec2::new(
        (screen.width() - 32.0).max(360.0),
        (screen.height() - 24.0).max(260.0),
    )
}

/// Maximum centered-dialog footprint for the current viewport.
pub fn dialog_screen_limit(ctx: &egui::Context) -> Vec2 {
    dialog_screen_limit_for(ctx.screen_rect())
}

/// Dims and blocks pointer input behind centered dialogs.
///
/// Must stay in [`egui::Order::Background`]: `egui::Window` renders in
/// `Order::Middle`, and any interactable layer that is moved above the window
/// (egui promotes a layer to the top of its own order when it is clicked)
/// would swallow every click meant for the dialog forever.
pub fn modal_scrim(ctx: &egui::Context, p: ThemePalette) {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("abdm_modal_scrim"))
        .order(egui::Order::Background)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            let alpha = if p.is_light { 48 } else { 110 };
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(alpha));
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_limit_clamps_desired_window_into_small_screens() {
        let small = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(820.0, 500.0));
        let limit = dialog_screen_limit_for(small);
        assert_eq!(limit, Vec2::new(788.0, 476.0));
        assert!(limit.x < 820.0 && limit.y < 500.0);

        let tiny = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 120.0));
        let floor = dialog_screen_limit_for(tiny);
        assert_eq!(floor, Vec2::new(360.0, 260.0));
    }

    #[test]
    fn compact_buttons_keep_compact_heights_with_uniform_corners() {
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let mut heights = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                heights.push((
                    "chip",
                    status_chip_button(ui, "限速：不限速", true, "tip", p)
                        .rect
                        .height(),
                ));
                heights.push((
                    "badge",
                    status_badge_button(ui, "Listening :15151", p.success, p.success_bg, "tip", p)
                        .rect
                        .height(),
                ));
                heights.push(("mini", mini_button(ui, "New", "tip", p).rect.height()));
                heights.push(("icon", icon_button(ui, "Clear", "tip", p).rect.height()));
                heights.push(("secondary", secondary_button(ui, "Cancel", p).rect.height()));
                heights.push((
                    "primary",
                    primary_button(ui, "Add URL", true, p).rect.height(),
                ));
            });
        });
        let h = |name: &str| {
            heights
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| *v)
                .unwrap_or_else(|| panic!("missing {name}: {heights:?}"))
        };
        assert_eq!(
            h("chip"),
            20.0,
            "status chip fits the 24px status-bar inner height"
        );
        assert_eq!(
            h("badge"),
            h("chip"),
            "bridge badge matches the speed-limit chip geometry"
        );
        assert_eq!(h("mini"), 22.0);
        assert_eq!(h("icon"), 24.0);
        assert_eq!(h("secondary"), 28.0);
        assert_eq!(h("primary"), 28.0);
    }

    #[test]
    fn settings_controls_share_standard_height() {
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let mut heights = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                heights.push((
                    "badge",
                    status_badge(ui, true, "Registered", "Not registered", p)
                        .rect
                        .height(),
                ));
                heights.push(("tab", tab_button(ui, "General", true, p).rect.height()));
                heights.push(("primary", primary_button(ui, "Save", true, p).rect.height()));
                heights.push(("secondary", secondary_button(ui, "Cancel", p).rect.height()));
                heights.push((
                    "danger_outline",
                    danger_outline_button(ui, "Unregister", p).rect.height(),
                ));
                heights.push(("raw", ui.button("Raw").rect.height()));
            });
        });
        for (name, height) in heights {
            assert_eq!(
                height, CONTROL_HEIGHT,
                "{name} should match standard control height"
            );
        }
    }

    #[test]
    fn modal_scrim_never_blocks_clicks_on_dialogs_after_scrim_click() {
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0));
        let win_pos = egui::pos2(200.0, 150.0);
        let win_size = Vec2::new(320.0, 200.0);
        let win_center = win_pos + win_size * 0.5;
        let mut dialog_clicked = false;

        let frame = |events: Vec<egui::Event>, clicked: &mut bool| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                modal_scrim(ctx, p);
                egui::Window::new("dialog")
                    .title_bar(false)
                    .fixed_pos(win_pos)
                    .fixed_size(win_size)
                    .show(ctx, |ui| {
                        let resp = ui.add(
                            egui::Button::new("OK").min_size(win_size - Vec2::new(16.0, 16.0)),
                        );
                        if resp.clicked() {
                            *clicked = true;
                        }
                    });
            });
        };
        let press = |pos: egui::Pos2| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        let release = |pos: egui::Pos2| {
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }]
        };

        // Warm-up frame so both the dialog and the scrim are already visible.
        frame(vec![], &mut dialog_clicked);
        // Click the dimmed scrim outside the dialog (egui promotes a clicked
        // area to the top of its order on the following frames).
        let scrim_pt = egui::pos2(40.0, 40.0);
        frame(press(scrim_pt), &mut dialog_clicked);
        frame(release(scrim_pt), &mut dialog_clicked);
        // Then click inside the dialog: it must still receive the click.
        frame(press(win_center), &mut dialog_clicked);
        frame(release(win_center), &mut dialog_clicked);

        assert!(
            dialog_clicked,
            "dialog controls must stay clickable after clicking the scrim"
        );
    }

    #[test]
    fn long_sidebar_labels_truncate_with_ellipsis_inside_available_width() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let (galley, truncated) = fit_text_with_ellipsis(
                    ui,
                    "a-very-long-queue-name-that-would-overflow-the-sidebar",
                    FontId::proportional(13.5),
                    Color32::BLACK,
                    90.0,
                );
                assert!(truncated);
                assert!(galley.size().x <= 90.0, "width={}", galley.size().x);
                assert!(galley.text().ends_with('…'));

                let (short, truncated_short) = fit_text_with_ellipsis(
                    ui,
                    "All (3)",
                    FontId::proportional(13.5),
                    Color32::BLACK,
                    90.0,
                );
                assert!(!truncated_short);
                assert_eq!(short.text(), "All (3)");
            });
        });
    }

    #[test]
    fn segmented_part_bar_tooltip_and_legend_localize_all_states_in_en_and_zh_cn() {
        use crate::i18n::{get, Locale};
        use crate::theme::{apply_theme, AppThemeKind};
        use abdm_core::PartDownloadStatus;
        use abdm_engine::UiPart;

        let make_part = |id: i64, status: PartDownloadStatus, pct: u8| UiPart {
            id,
            status,
            from: id * 100,
            to: Some(id * 100 + 99),
            current: id * 100 + i64::from(pct),
            how_much_proceed: i64::from(pct),
            percent: Some(pct),
            length: Some(100),
            part_space: 0.2,
        };
        let parts = vec![
            make_part(0, PartDownloadStatus::Completed, 100),
            make_part(1, PartDownloadStatus::ReceivingData, 50),
            make_part(2, PartDownloadStatus::Connecting, 0),
            make_part(
                3,
                PartDownloadStatus::Canceled {
                    reason: "timeout".into(),
                    is_normal: false,
                },
                10,
            ),
            make_part(4, PartDownloadStatus::Idle, 0),
        ];

        for locale in [Locale::En, Locale::ZhCn] {
            let s = get(locale);
            assert_eq!(
                format_segment_tooltip(&parts[0], s),
                format!("#0, {}, 100%", s.progress.segment_completed)
            );
            assert_eq!(
                format_segment_tooltip(&parts[1], s),
                format!("#1, {}, 50%", s.progress.segment_receiving)
            );
            assert_eq!(
                format_segment_tooltip(&parts[2], s),
                format!("#2, {}, 0%", s.progress.segment_connecting)
            );
            assert_eq!(
                format_segment_tooltip(&parts[3], s),
                format!("#3, {}, 10%", s.progress.segment_canceled)
            );
            assert_eq!(
                format_segment_tooltip(&parts[4], s),
                format!("#4, {}, 0%", s.progress.segment_idle)
            );

            let ctx = egui::Context::default();
            let p = apply_theme(&ctx, AppThemeKind::Light);
            let entries = segment_legend_entries(&parts, s, p);
            assert_eq!(entries.len(), 5);
            assert!(entries
                .iter()
                .all(|(_, label, count)| !label.is_empty() && *count == 1));
            assert_eq!(
                entries[4].0, p.muted,
                "Idle segment legend must use opaque muted swatch"
            );

            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_segmented_part_bar_labeled(ui, &parts, s, p);
                });
            });
        }
    }
}
