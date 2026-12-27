mod batch;
mod batch_row;
mod build;
mod model;
mod multi_view;
mod single_view;
mod state;
mod submit;
#[cfg(test)]
mod tests;
mod view;
mod wildcard_view;

use self::batch::extract_urls_from_text;
use super::{AbdmApp, ToastKind};
use crate::backend::AddDownloadPrefill;
use crate::i18n::{BatchAddKind, Strings};

pub(super) use model::{AddAction, AddDialogMode, AddDialogState, BatchAddResult, ProbeResult};

const ADD_DIALOG_SINGLE_SIZE: egui::Vec2 = egui::Vec2::new(620.0, 455.0);
const ADD_DIALOG_MULTI_SIZE: egui::Vec2 = egui::Vec2::new(840.0, 580.0);
const ADD_DIALOG_MIN_SIZE: egui::Vec2 = egui::Vec2::new(500.0, 360.0);
const ADD_DIALOG_TITLE_BAR_ALLOWANCE: f32 = 32.0;

pub(super) fn render_threads_input(
    ui: &mut egui::Ui,
    state: &mut AddDialogState,
    width: f32,
) -> egui::Response {
    let resp = ui.add_sized(
        [width, 24.0],
        egui::DragValue::new(&mut state.threads).range(1..=32),
    );
    if resp.changed() {
        state.threads_manual = true;
    }
    resp
}

pub(super) fn render_speed_limit_input(
    ui: &mut egui::Ui,
    state: &mut AddDialogState,
    width: f32,
    s: &Strings,
    p: crate::theme::ThemePalette,
) -> egui::Response {
    let resp = ui.add_sized(
        [width, 24.0],
        egui::DragValue::new(&mut state.speed_limit_kbps).range(0..=1_000_000),
    );
    if resp.changed() {
        state.speed_limit_manual = true;
    }
    ui.label(
        egui::RichText::new(s.add_dialog.speed_limit_hint)
            .small()
            .color(p.muted),
    );
    resp
}

#[derive(Default)]
pub(super) struct AddDialogWindowMeta {
    title: Option<String>,
    position: Option<egui::Pos2>,
    expanded_for_multi: bool,
}

impl AddDialogWindowMeta {
    fn position_for(&mut self, ctx: &egui::Context, size: egui::Vec2) -> egui::Pos2 {
        if let Some(pos) = self.position {
            return pos;
        }
        let pos = centered_dialog_position(ctx, size);
        self.position = Some(pos);
        pos
    }

    fn sync_title(&mut self, ctx: &egui::Context, viewport: egui::ViewportId, title: &str) {
        match self.title.as_deref() {
            Some(prev) if prev == title => {}
            Some(_) => {
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Title(title.to_owned()));
                self.title = Some(title.to_owned());
            }
            None => self.title = Some(title.to_owned()),
        }
    }

    fn reset(&mut self) {
        self.title = None;
        self.position = None;
        self.expanded_for_multi = false;
    }
}

fn add_dialog_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("abdm_add_download_window")
}

pub(super) fn centered_dialog_position(ctx: &egui::Context, size: egui::Vec2) -> egui::Pos2 {
    let (outer_center, monitor_size) = ctx.input(|i| {
        let vp = i.viewport();
        (vp.outer_rect.map(|r| r.center()), vp.monitor_size)
    });
    let visible_center = outer_center.filter(|c| {
        c.x.is_finite()
            && c.y.is_finite()
            && (-10_000.0..60_000.0).contains(&c.x)
            && (-10_000.0..60_000.0).contains(&c.y)
    });
    let total_h = size.y + ADD_DIALOG_TITLE_BAR_ALLOWANCE;
    match (visible_center, monitor_size) {
        (Some(c), _) => egui::pos2(c.x - size.x * 0.5, c.y - total_h * 0.5),
        (None, Some(m)) => egui::pos2((m.x - size.x) * 0.5, (m.y - total_h) * 0.5),
        (None, None) => egui::pos2(320.0, 220.0),
    }
}

pub(super) fn should_open_single_batch_progress(
    res: &BatchAddResult,
    show_download_progress_dialog: bool,
) -> bool {
    matches!(res.action, AddAction::StartNow)
        && res.added_items.len() == 1
        && res.start_failed == 0
        && show_download_progress_dialog
}

pub(super) fn resolve_batch_add_toast(res: &BatchAddResult, s: &Strings) -> (ToastKind, String) {
    let added = res.added_items.len();
    if added == 0 && res.failed > 0 {
        let err = res.first_error.as_deref().unwrap_or(s.common.unknown);
        return (ToastKind::Error, s.fmt_add_failed(err));
    }

    if matches!(res.action, AddAction::StartNow) {
        let started = added
            .saturating_sub(res.start_failed)
            .saturating_sub(res.waiting);
        if started == 0 && res.waiting == 0 && res.start_failed > 0 {
            let err = res.first_error.as_deref().unwrap_or(s.common.unknown);
            return (
                ToastKind::Error,
                s.fmt_batch_start_all_failed(added, res.failed, err),
            );
        }
        let kind = if res.failed > 0 || res.start_failed > 0 || res.waiting > 0 {
            ToastKind::Info
        } else {
            ToastKind::Success
        };
        return (
            kind,
            s.fmt_batch_add_summary(
                BatchAddKind::StartNow,
                added,
                res.waiting,
                res.start_failed,
                res.failed,
            ),
        );
    }

    let action_kind = match res.action {
        AddAction::StartNow => BatchAddKind::StartNow,
        AddAction::AddToQueue => BatchAddKind::AddToQueue,
        AddAction::DownloadLater => BatchAddKind::DownloadLater,
    };
    let kind = if res.failed > 0 {
        ToastKind::Info
    } else {
        ToastKind::Success
    };
    (
        kind,
        s.fmt_batch_add_summary(action_kind, added, 0, 0, res.failed),
    )
}

impl AbdmApp {
    pub(super) fn open_add_dialog_from_clipboard(&mut self) {
        let prefills = abdm_win::clipboard::read_text()
            .ok()
            .flatten()
            .map(|text| {
                extract_urls_from_text(&text)
                    .into_iter()
                    .map(AddDownloadPrefill::from_url)
                    .collect()
            })
            .unwrap_or_default();
        self.open_add_dialog_with_prefills(prefills);
    }

    pub(super) fn open_add_dialog_with_prefills(&mut self, mut prefills: Vec<AddDownloadPrefill>) {
        if let Some(dialog) = self.add_dialog.as_mut() {
            if prefills.is_empty() {
                self.request_add_dialog_focus();
                return;
            }
            if !dialog.is_blank_single() {
                let cats = self.categories.read().clone();
                let added = dialog.merge_incoming_prefills(
                    prefills,
                    &self.settings.default_download_folder,
                    &cats,
                    self.strings,
                );
                if dialog.mode == AddDialogMode::Wildcard {
                    self.set_toast(
                        ToastKind::Info,
                        self.strings.fmt_browser_capture_merged(added),
                    );
                }
                self.request_add_dialog_focus();
                return;
            }
        }
        if prefills.is_empty() {
            if let Some(text) = abdm_win::clipboard::read_text().ok().flatten() {
                let urls = extract_urls_from_text(&text);
                if !urls.is_empty() {
                    prefills = urls.into_iter().map(AddDownloadPrefill::from_url).collect();
                }
            }
        }
        let cats = self.categories.read().clone();
        self.add_dialog = Some(AddDialogState::from_prefills(
            prefills,
            &self.settings.default_download_folder,
            self.settings.thread_count,
            &cats,
        ));
        self.request_add_dialog_focus();
    }

    pub(super) fn request_add_dialog_focus(&mut self) {
        self.focus_add_dialog_frames = 2;
    }

    pub(super) fn handle_batch_add_results(&mut self, ctx: &egui::Context) {
        let s = self.strings;
        let mut any_added = false;
        let mut any_cat_changed = false;
        let mut last_result: Option<BatchAddResult> = None;

        while let Ok(res) = self.batch_add_result_rx.try_recv() {
            if !res.added_items.is_empty() {
                any_added = true;
                for &(id, cat_id) in &res.added_items {
                    if let Some(cid) = cat_id {
                        self.item_categories.write().insert(id, cid);
                        let mut cats = self.categories.write();
                        if let Some(c) = cats.iter_mut().find(|c| c.id == cid) {
                            c.add_item(id);
                            any_cat_changed = true;
                        }
                    }
                }
                if let Some(&(first_id, _)) = res.added_items.first() {
                    self.selection.select_single(first_id);
                }
                if should_open_single_batch_progress(
                    &res,
                    self.settings.show_download_progress_dialog,
                ) {
                    let id = res.added_items[0].0;
                    self.open_progress_windows.insert(id);
                    self.pending_progress_opens
                        .insert(id, std::time::Instant::now());
                }
            }
            last_result = Some(res);
        }

        let Some(res) = last_result else {
            return;
        };
        if any_cat_changed {
            self.persist_categories();
        }
        if any_added {
            self.rows_cache.mark_dirty();
            self.refresh_snapshot_now();
        }
        ctx.request_repaint();

        let (kind, msg) = resolve_batch_add_toast(&res, s);
        self.set_toast(kind, msg);
    }
}
