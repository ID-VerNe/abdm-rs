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

pub(super) use model::{AddAction, AddDialogMode, AddDialogState, BatchAddResult, ProbeResult};

const ADD_DIALOG_SINGLE_SIZE: egui::Vec2 = egui::Vec2::new(620.0, 455.0);
const ADD_DIALOG_MULTI_SIZE: egui::Vec2 = egui::Vec2::new(840.0, 580.0);
const ADD_DIALOG_MIN_SIZE: egui::Vec2 = egui::Vec2::new(500.0, 360.0);
const ADD_DIALOG_TITLE_BAR_ALLOWANCE: f32 = 32.0;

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

impl AbdmApp {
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
                if matches!(res.action, AddAction::StartNow)
                    && res.added_items.len() == 1
                    && self.settings.show_download_progress_dialog
                {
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

        let succeeded = res.added_items.len();
        if succeeded == 0 && res.failed > 0 {
            let err = res
                .first_error
                .unwrap_or_else(|| s.common.unknown.to_string());
            self.set_toast(ToastKind::Error, s.fmt_add_failed(&err));
        } else {
            let (verb_en, verb_zh) = match res.action {
                AddAction::StartNow => ("Started", "已开始"),
                AddAction::AddToQueue => ("Queued", "已加入队列"),
                AddAction::DownloadLater => ("Added", "已添加"),
            };
            let kind = if res.failed > 0 {
                ToastKind::Info
            } else {
                ToastKind::Success
            };
            self.set_toast(
                kind,
                s.fmt_batch_add_summary(verb_en, verb_zh, succeeded, res.failed),
            );
        }
    }
}
