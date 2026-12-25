mod link_editor;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use abdm_core::{DownloadId, DownloadJobStatus};
use abdm_engine::{CompletedDownloadItemState, ProcessingDownloadItemState};
use egui::RichText;

use super::widgets::{
    dialog_footer_divider, dialog_footer_frame, inline_banner, primary_button, progress_bar,
    render_segmented_part_bar_labeled, secondary_button, RowAction,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::Strings;
use crate::theme::ThemePalette;
use crate::view_model::{
    format_bytes, format_elapsed_ms, format_eta, format_optional_bytes_localized, format_speed,
};
pub(super) use link_editor::{LinkEditorLoadResult, LinkEditorSaveResult};
use link_editor::{
    apply_credentials_update, build_updated_credentials, render_inline_link_editor,
    render_link_row, validate_link_editor_draft, LinkEditorAction, LinkEditorState,
};

/// Default / minimum logical window sizes for the standalone download windows.
const PROGRESS_DEFAULT_SIZE: egui::Vec2 = egui::Vec2::new(600.0, 460.0);
const PROGRESS_MIN_SIZE: egui::Vec2 = egui::Vec2::new(460.0, 280.0);
const COMPLETED_DEFAULT_SIZE: egui::Vec2 = egui::Vec2::new(500.0, 240.0);
const COMPLETED_MIN_SIZE: egui::Vec2 = egui::Vec2::new(420.0, 200.0);
const PREPARING_DEFAULT_SIZE: egui::Vec2 = egui::Vec2::new(380.0, 140.0);
const PREPARING_MIN_SIZE: egui::Vec2 = egui::Vec2::new(320.0, 110.0);

/// Bookkeeping for native progress windows (cached titles, first-frame positions,
/// and per-download inline link editor state).
#[derive(Default)]
pub(super) struct ProgressWindowMeta {
    titles: HashMap<DownloadId, String>,
    positions: HashMap<DownloadId, egui::Pos2>,
    link_editors: HashMap<DownloadId, LinkEditorState>,
}

impl ProgressWindowMeta {
    pub(super) fn needs_fast_repaint(&self) -> bool {
        self.link_editors.values().any(|e| e.loading || e.saving)
    }

    fn initial_position(
        &mut self,
        ctx: &egui::Context,
        id: DownloadId,
        size: egui::Vec2,
    ) -> egui::Pos2 {
        if let Some(pos) = self.positions.get(&id) {
            return *pos;
        }
        let parent_center = ctx
            .input(|i| i.viewport().outer_rect)
            .map(|r| r.center())
            .unwrap_or_else(|| egui::pos2(360.0, 260.0));
        let cascade = (self.positions.len().min(6) as f32) * 26.0;
        let pos = egui::pos2(
            parent_center.x - size.x * 0.5 + cascade,
            parent_center.y - size.y * 0.5 + cascade,
        );
        self.positions.insert(id, pos);
        pos
    }

    fn sync_title(
        &mut self,
        ctx: &egui::Context,
        id: DownloadId,
        viewport: egui::ViewportId,
        title: &str,
    ) {
        match self.titles.get(&id) {
            Some(prev) if prev == title => {}
            Some(_) => {
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Title(title.to_owned()));
                self.titles.insert(id, title.to_owned());
            }
            None => {
                self.titles.insert(id, title.to_owned());
            }
        }
    }

    fn retain_open(&mut self, open: &HashSet<DownloadId>) {
        self.titles.retain(|id, _| open.contains(id));
        self.positions.retain(|id, _| open.contains(id));
        self.link_editors.retain(|id, _| open.contains(id));
    }
}

fn progress_viewport_id(id: DownloadId) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("progress_win", id))
}

fn progress_viewport_builder(
    title: &str,
    size: egui::Vec2,
    min_size: egui::Vec2,
    pos: egui::Pos2,
) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_min_inner_size(min_size)
        .with_resizable(true)
        .with_position(pos)
}

/// Pinned action-bar renderer for a progress window; returns `true` when it
/// requested the window to close.
type DialogFooter<'a> = Box<dyn FnMut(&mut egui::Ui) -> bool + 'a>;

/// Geometry and identity of a standalone progress window.
struct ProgressWindowSpec<'a> {
    id: DownloadId,
    title: &'a str,
    size: egui::Vec2,
    min_size: egui::Vec2,
}

fn progress_panel_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.background)
        .inner_margin(egui::Margin::same(14))
}

impl AbdmApp {
    pub(super) fn open_progress_with_link_editor(&mut self, ctx: &egui::Context, id: DownloadId) {
        self.selection.select_single(id);
        self.open_progress_windows.insert(id);
        let editor = self.progress_window_meta.link_editors.entry(id).or_default();
        editor.expanded = true;
        editor.focus_url_requested = true;
        editor.submit_error = None;
        self.spawn_load_link_credentials(ctx, id, true);
        ctx.send_viewport_cmd_to(progress_viewport_id(id), egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(super) fn handle_link_editor_results(&mut self, ctx: &egui::Context) {
        let mut needs_repaint = false;

        while let Ok(res) = self.link_load_rx.try_recv() {
            needs_repaint = true;
            if !self.open_progress_windows.contains(&res.id) {
                continue;
            }
            let editor = self
                .progress_window_meta
                .link_editors
                .entry(res.id)
                .or_default();
            match res.result {
                Ok(Some(creds)) => editor.apply_loaded(creds, res.populate_draft),
                Ok(None) => editor.apply_load_error(format!("Download #{} not found.", res.id)),
                Err(err) => editor.apply_load_error(err),
            }
        }

        let mut any_saved = false;
        while let Ok(res) = self.link_save_rx.try_recv() {
            needs_repaint = true;
            match res.result {
                Ok(creds) => {
                    any_saved = true;
                    if let Some(editor) = self.progress_window_meta.link_editors.get_mut(&res.id) {
                        editor.apply_saved(creds);
                    }
                    self.set_toast(ToastKind::Success, self.strings.toast.link_updated);
                }
                Err(err) => {
                    if let Some(editor) = self.progress_window_meta.link_editors.get_mut(&res.id) {
                        editor.apply_save_error(err.clone());
                    }
                    self.set_toast(ToastKind::Error, err);
                }
            }
        }

        if any_saved {
            self.rows_cache.mark_dirty();
            self.refresh_snapshot_now();
        }
        if needs_repaint {
            ctx.request_repaint();
        }
    }

    fn spawn_load_link_credentials(
        &mut self,
        ctx: &egui::Context,
        id: DownloadId,
        populate_draft: bool,
    ) {
        let editor = self.progress_window_meta.link_editors.entry(id).or_default();
        if editor.loading {
            return;
        }
        editor.loading = true;
        editor.prefetched = true;

        let mgr = Arc::clone(&self.manager);
        let tx = self.link_load_tx.clone();
        let egui_ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = mgr
                .get_download(id)
                .await
                .map(|opt| opt.map(|item| item.credentials()))
                .map_err(|e| format!("{e}"));
            let _ = tx.send(LinkEditorLoadResult {
                id,
                result,
                populate_draft,
            });
            egui_ctx.request_repaint();
        });
    }

    fn spawn_save_link_credentials(
        &mut self,
        ctx: &egui::Context,
        id: DownloadId,
        resume_after: bool,
    ) {
        let s = self.strings;
        let Some(editor) = self.progress_window_meta.link_editors.get_mut(&id) else {
            return;
        };
        if editor.saving || editor.loading {
            return;
        }
        if !validate_link_editor_draft(&editor.url_draft, &editor.headers_draft, s).is_empty() {
            return;
        }
        let Some(base) = editor.base_credentials.as_ref() else {
            return;
        };

        let old_link = base.link().to_string();
        let updated_creds =
            build_updated_credentials(base, &editor.url_draft, &editor.headers_draft);
        editor.saving = true;
        editor.submit_error = None;

        let mgr = Arc::clone(&self.manager);
        let tx = self.link_save_tx.clone();
        let egui_ctx = ctx.clone();
        self.rt.spawn(async move {
            let result =
                apply_credentials_update(&mgr, id, &old_link, updated_creds, resume_after)
                    .await
                    .map(|item| item.credentials());
            let _ = tx.send(LinkEditorSaveResult { id, result });
            egui_ctx.request_repaint();
        });
    }

    pub(super) fn render_progress_windows(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        let s = self.strings;
        let ids: Vec<DownloadId> = self.open_progress_windows.iter().copied().collect();
        let mut to_close = Vec::new();
        let mut actions = Vec::new();
        let mut link_actions = Vec::new();
        let mut prefetch_ids = Vec::new();

        for id in ids {
            let active = self.snapshot.active.iter().find(|a| a.id == id);
            let completed = self.snapshot.completed.iter().find(|c| c.id == id);

            let mut close_clicked = false;
            let mut closed_by_os = false;
            let mut should_show = true;
            if active.is_some() || completed.is_some() {
                self.pending_progress_opens.remove(&id);
            }
            if let Some(a) = active {
                let mut editor = self
                    .progress_window_meta
                    .link_editors
                    .remove(&id)
                    .unwrap_or_default();
                if !editor.prefetched && !editor.loading {
                    if let Some(job) = self.manager.get_job(id) {
                        editor.apply_loaded(job.download_item().credentials(), false);
                    } else {
                        prefetch_ids.push(id);
                    }
                }

                let elapsed_ms = a
                    .start_time
                    .map(|st| (chrono::Utc::now().timestamp_millis() - st).max(0) as u64)
                    .unwrap_or(0);
                let title = s.fmt_progress_window_title(a.percent.unwrap_or(0), &a.name);
                let error_reason = match &a.status {
                    DownloadJobStatus::Canceled {
                        reason,
                        is_normal: false,
                    } => Some(reason.as_str()),
                    _ => None,
                };

                let mut escape_pressed = false;
                let (clicked, os_closed) = Self::show_progress_viewport(
                    ctx,
                    &mut self.progress_window_meta,
                    p,
                    ProgressWindowSpec {
                        id,
                        title: &title,
                        size: PROGRESS_DEFAULT_SIZE,
                        min_size: PROGRESS_MIN_SIZE,
                    },
                    !editor.expanded,
                    &mut escape_pressed,
                    |ui| {
                        render_active_progress_body(
                            ui,
                            a,
                            error_reason,
                            elapsed_ms,
                            &mut editor,
                            s,
                            p,
                            &mut link_actions,
                        );
                    },
                    Some(Box::new(|ui: &mut egui::Ui| {
                        render_active_progress_footer(ui, a, s, p, &mut actions)
                    })),
                );
                if escape_pressed && editor.expanded {
                    editor.collapse();
                }
                self.progress_window_meta.link_editors.insert(id, editor);
                close_clicked = clicked;
                closed_by_os = os_closed;
            } else if let Some(c) = completed {
                self.progress_window_meta.link_editors.remove(&id);
                let title = s.fmt_completed_window_title(&c.name);
                let mut escape_pressed = false;
                let (clicked, os_closed) = Self::show_progress_viewport(
                    ctx,
                    &mut self.progress_window_meta,
                    p,
                    ProgressWindowSpec {
                        id,
                        title: &title,
                        size: COMPLETED_DEFAULT_SIZE,
                        min_size: COMPLETED_MIN_SIZE,
                    },
                    true,
                    &mut escape_pressed,
                    |ui| render_completed_progress_body(ui, c, s, p),
                    Some(Box::new(|ui: &mut egui::Ui| {
                        render_completed_progress_footer(ui, c, s, p, &mut actions)
                    })),
                );
                close_clicked = clicked;
                closed_by_os = os_closed;
            } else if self
                .pending_progress_opens
                .get(&id)
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3))
                || self.manager.get_job_status(id).is_some()
            {
                let mut escape_pressed = false;
                let (clicked, os_closed) = Self::show_progress_viewport(
                    ctx,
                    &mut self.progress_window_meta,
                    p,
                    ProgressWindowSpec {
                        id,
                        title: s.table.status_preparing,
                        size: PREPARING_DEFAULT_SIZE,
                        min_size: PREPARING_MIN_SIZE,
                    },
                    true,
                    &mut escape_pressed,
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(s.table.status_preparing);
                        });
                    },
                    None,
                );
                close_clicked = clicked;
                closed_by_os = os_closed;
            } else {
                should_show = false;
            }

            if !should_show || close_clicked || closed_by_os {
                self.pending_progress_opens.remove(&id);
                to_close.push(id);
            }
        }

        for id in to_close {
            self.open_progress_windows.remove(&id);
        }
        self.progress_window_meta
            .retain_open(&self.open_progress_windows);

        for id in prefetch_ids {
            if self.open_progress_windows.contains(&id) {
                self.spawn_load_link_credentials(ctx, id, false);
            }
        }

        for action in link_actions {
            match action {
                LinkEditorAction::ToggleExpand(id) => {
                    let is_expanded = self
                        .progress_window_meta
                        .link_editors
                        .get(&id)
                        .is_some_and(|e| e.expanded);
                    if is_expanded {
                        if let Some(editor) = self.progress_window_meta.link_editors.get_mut(&id) {
                            editor.collapse();
                        }
                    } else {
                        let editor = self
                            .progress_window_meta
                            .link_editors
                            .entry(id)
                            .or_default();
                        editor.expanded = true;
                        editor.focus_url_requested = true;
                        editor.submit_error = None;
                        self.spawn_load_link_credentials(ctx, id, true);
                    }
                }
                LinkEditorAction::OpenSourcePage(url) => {
                    if let Err(e) = abdm_win::shell::open_url(&url) {
                        tracing::warn!(url = %url, "Failed to open download source page: {e}");
                        self.set_toast(ToastKind::Error, format!("{e}"));
                    }
                }
                LinkEditorAction::Apply { id, resume_after } => {
                    self.spawn_save_link_credentials(ctx, id, resume_after);
                }
                LinkEditorAction::Cancel(id) => {
                    if let Some(editor) = self.progress_window_meta.link_editors.get_mut(&id) {
                        editor.collapse();
                    }
                }
            }
        }

        for action in actions {
            self.execute_row_action(ctx, action);
        }
    }

    /// Shows a download detail window in its own native top-level window so it
    /// can be moved anywhere on the desktop (including outside the main window).
    ///
    /// The body scrolls inside the central panel while the optional `footer`
    /// stays pinned to the bottom edge, so primary actions (pause/resume, open,
    /// close) are always directly clickable regardless of content height.
    #[allow(clippy::too_many_arguments)]
    fn show_progress_viewport(
        ctx: &egui::Context,
        meta: &mut ProgressWindowMeta,
        p: ThemePalette,
        spec: ProgressWindowSpec<'_>,
        escape_closes_window: bool,
        escape_pressed: &mut bool,
        mut body: impl FnMut(&mut egui::Ui),
        mut footer: Option<DialogFooter<'_>>,
    ) -> (bool, bool) {
        let ProgressWindowSpec {
            id,
            title,
            size,
            min_size,
        } = spec;
        let viewport_id = progress_viewport_id(id);
        let pos = meta.initial_position(ctx, id, size);
        meta.sync_title(ctx, id, viewport_id, title);
        let builder = progress_viewport_builder(title, size, min_size, pos);
        let mut closed_by_os = false;
        let mut close_clicked = false;

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ctx, _class| {
            closed_by_os = vp_ctx.input(|i| i.viewport().close_requested());
            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                *escape_pressed = true;
                if escape_closes_window {
                    close_clicked = true;
                }
            }
            if let Some(footer) = footer.as_mut() {
                egui::TopBottomPanel::bottom(egui::Id::new(("prog_footer", id)))
                    .frame(dialog_footer_frame(p))
                    .show(vp_ctx, |ui| {
                        dialog_footer_divider(ui, p);
                        close_clicked |= footer(ui);
                    });
            }
            egui::CentralPanel::default()
                .frame(progress_panel_frame(p))
                .show(vp_ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("prog_scroll", id))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            body(ui);
                        });
                });
        });

        (close_clicked, closed_by_os)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_active_progress_body(
    ui: &mut egui::Ui,
    a: &ProcessingDownloadItemState,
    error_reason: Option<&str>,
    elapsed_ms: u64,
    editor: &mut LinkEditorState,
    s: &Strings,
    p: ThemePalette,
    link_actions: &mut Vec<LinkEditorAction>,
) {
    ui.add(egui::Label::new(RichText::new(&a.name).strong()).truncate())
        .on_hover_text(&a.name);
    ui.add_space(4.0);
    render_link_row(
        ui,
        a.id,
        &a.download_link,
        error_reason.is_some(),
        editor,
        s,
        p,
        link_actions,
    );
    if editor.expanded {
        render_inline_link_editor(ui, a.id, editor, s, p, link_actions);
    }
    ui.add_space(8.0);

    if let Some(err) = error_reason {
        let banner = format!(
            "{}: {}\n{}",
            s.progress.error_label, err, s.progress.error_fix_hint
        );
        inline_banner(
            ui,
            &banner,
            p.error,
            p.error_bg,
            p.error.linear_multiply(0.45),
        );
        ui.add_space(8.0);
    }

    let value_max_w = (ui.available_width() - 88.0).max(140.0);
    egui::Grid::new(("prog_grid", a.id))
        .num_columns(2)
        .spacing([14.0, 6.0])
        .show(ui, |ui| {
            let field_label = |ui: &mut egui::Ui, text: &str| {
                ui.label(RichText::new(text).color(p.muted));
            };
            field_label(ui, s.progress.status);
            ui.label(status_text_long_localized(&a.status, a.is_waiting, s));
            ui.end_row();
            field_label(ui, s.progress.downloaded);
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    format_bytes(a.progress.max(0) as u64),
                    format_optional_bytes_localized(
                        (a.content_length > 0).then_some(a.content_length as u64),
                        s,
                    )
                ))
                .monospace(),
            );
            ui.end_row();
            field_label(ui, s.progress.speed);
            ui.label(
                RichText::new(s.fmt_speed_with_avg(
                    &format_speed(a.speed),
                    &format_speed(a.average_speed),
                ))
                .monospace(),
            );
            ui.end_row();
            field_label(ui, s.progress.eta_elapsed);
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    format_eta(a.remaining_time),
                    format_elapsed_ms(elapsed_ms)
                ))
                .monospace(),
            );
            ui.end_row();
            field_label(ui, s.progress.resume_support);
            let (txt, col) = match a.support_resume {
                Some(true) => (s.progress.resume_yes, p.success),
                Some(false) => (s.progress.resume_no, p.warning),
                None => (s.progress.resume_unknown, p.muted),
            };
            ui.label(RichText::new(txt).color(col));
            ui.end_row();
            field_label(ui, s.progress.save_path);
            ui.scope(|ui| {
                ui.set_max_width(value_max_w);
                ui.add(egui::Label::new(RichText::new(&a.save_location).small()).truncate())
                    .on_hover_text(&a.save_location);
            });
            ui.end_row();
        });

    ui.add_space(10.0);
    let frac = a.percent.map(|v| v as f32 / 100.0).unwrap_or(0.0);
    let pct_txt = format!("{}%", a.percent.unwrap_or(0));
    progress_bar(ui, frac, p.primary, 18.0, Some(&pct_txt), p);

    ui.add_space(10.0);
    ui.label(
        RichText::new(s.fmt_segments_count(a.parts.len()))
            .small()
            .color(p.muted),
    );
    ui.add_space(4.0);
    render_segmented_part_bar_labeled(ui, &a.parts, s.progress.no_segments, p);
}

fn render_active_progress_footer(
    ui: &mut egui::Ui,
    a: &ProcessingDownloadItemState,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<RowAction>,
) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        if a.can_be_paused() {
            if primary_button(ui, s.progress.pause, true, p).clicked() {
                actions.push(RowAction::Pause(a.id));
            }
        } else if a.can_be_resumed() && primary_button(ui, s.progress.resume, true, p).clicked() {
            actions.push(RowAction::Resume(a.id));
        }
        if secondary_button(ui, s.progress.reset, p).clicked() {
            actions.push(RowAction::Reset(a.id));
        }
        if secondary_button(ui, s.progress.show_in_folder, p).clicked() {
            actions.push(RowAction::OpenFolder(PathBuf::from(&a.save_location)));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary_button(ui, s.progress.close, p).clicked() {
                close_clicked = true;
            }
        });
    });
    close_clicked
}

fn render_completed_progress_body(
    ui: &mut egui::Ui,
    c: &CompletedDownloadItemState,
    s: &Strings,
    p: ThemePalette,
) {
    ui.label(
        RichText::new(s.progress.completed_heading)
            .color(p.success)
            .strong(),
    );
    ui.add_space(6.0);
    ui.add(egui::Label::new(RichText::new(&c.name).strong()).truncate())
        .on_hover_text(&c.name);
    ui.label(
        RichText::new(format_optional_bytes_localized(
            (c.content_length > 0).then_some(c.content_length as u64),
            s,
        ))
        .small()
        .color(p.muted),
    );
    ui.add(egui::Label::new(RichText::new(&c.save_location).small().color(p.muted)).truncate())
        .on_hover_text(&c.save_location);
}

fn render_completed_progress_footer(
    ui: &mut egui::Ui,
    c: &CompletedDownloadItemState,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<RowAction>,
) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        if primary_button(ui, s.progress.open_file, true, p).clicked() {
            actions.push(RowAction::OpenFile(PathBuf::from(&c.save_location)));
        }
        if secondary_button(ui, s.progress.show_in_folder, p).clicked() {
            actions.push(RowAction::OpenFolder(PathBuf::from(&c.save_location)));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary_button(ui, s.progress.close, p).clicked() {
                close_clicked = true;
            }
        });
    });
    close_clicked
}

fn status_text_long_localized(status: &DownloadJobStatus, is_waiting: bool, s: &Strings) -> String {
    if is_waiting {
        return s.table.status_waiting_in_queue.to_string();
    }
    match status {
        DownloadJobStatus::Downloading => s.table.status_downloading.to_string(),
        DownloadJobStatus::Resuming => s.table.status_resuming.to_string(),
        DownloadJobStatus::PreparingFile { percent: Some(pct) } => {
            s.fmt_status_preparing_pct((*pct).clamp(0, 100) as u8)
        }
        DownloadJobStatus::PreparingFile { percent: None } => s.table.status_preparing.to_string(),
        DownloadJobStatus::Retrying {
            time_until_retry_ms,
        } => s.fmt_status_retrying(*time_until_retry_ms as f64 / 1000.0),
        DownloadJobStatus::Canceled {
            reason,
            is_normal: false,
        } => s.fmt_status_error(reason),
        DownloadJobStatus::Canceled { is_normal: true, .. } => s.table.status_paused.to_string(),
        DownloadJobStatus::Idle => s.table.status_idle.to_string(),
        DownloadJobStatus::Finished => s.table.status_finished.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_meta_keeps_position_stable_and_cascades_new_windows() {
        let ctx = egui::Context::default();
        let mut meta = ProgressWindowMeta::default();
        let size = egui::vec2(600.0, 520.0);

        let first = meta.initial_position(&ctx, 1, size);
        let again = meta.initial_position(&ctx, 1, size);
        assert_eq!(first, again);

        let second = meta.initial_position(&ctx, 2, size);
        assert_ne!(first, second);

        meta.link_editors.entry(1).or_default().expanded = true;
        meta.link_editors.entry(2).or_default().expanded = true;

        let mut open = HashSet::new();
        open.insert(1);
        meta.retain_open(&open);
        assert_eq!(meta.positions.len(), 1);
        assert!(meta.positions.contains_key(&1));
        assert!(!meta.positions.contains_key(&2));
        assert!(meta.link_editors.contains_key(&1));
        assert!(!meta.link_editors.contains_key(&2));
    }

    #[test]
    fn progress_viewport_ids_are_distinct_per_download() {
        assert_ne!(progress_viewport_id(1), progress_viewport_id(2));
        assert_eq!(progress_viewport_id(1), progress_viewport_id(1));
    }

    #[test]
    fn dialog_window_defaults_are_not_smaller_than_minimums() {
        for (default, min) in [
            (PROGRESS_DEFAULT_SIZE, PROGRESS_MIN_SIZE),
            (COMPLETED_DEFAULT_SIZE, COMPLETED_MIN_SIZE),
            (PREPARING_DEFAULT_SIZE, PREPARING_MIN_SIZE),
        ] {
            let (default, min) = (std::hint::black_box(default), std::hint::black_box(min));
            assert!(default.x >= min.x, "{default:?} narrower than {min:?}");
            assert!(default.y >= min.y, "{default:?} shorter than {min:?}");
        }
    }
}
