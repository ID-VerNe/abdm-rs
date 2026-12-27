//! Read-only About tab: app identity, feedback channels, and project credits.

use std::path::Path;

use egui::{RichText, TextureHandle, Vec2};

use super::super::widgets::{card_frame, secondary_button, section_heading};
use super::SettingsDraft;
use crate::i18n::Strings;
use crate::theme::ThemePalette;

const REPO_URL: &str = "https://github.com/ID-VerNe/abdm-rs";
const ISSUES_URL: &str = "https://github.com/ID-VerNe/abdm-rs/issues";
const AUTHOR: &str = "ID-VerNe";
const UPSTREAM: &str = "amir1376/ABDownloadManager";
const LICENSE: &str = "Apache-2.0";

const SECTION_GAP: f32 = 14.0;
const ITEM_GAP: f32 = 6.0;

/// Opens `url` in the default browser; failures surface in the dialog footer.
fn open_link(url: &str, draft: &mut SettingsDraft, s: &Strings) {
    match abdm_win::shell::open_url(url) {
        Ok(()) => draft.feedback = None,
        Err(e) => {
            draft.feedback = Some((false, s.fmt_about_open_failed(&e.to_string())));
        }
    }
}

pub(super) fn render_about_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    icon: &TextureHandle,
    logs_dir: &Path,
    s: &Strings,
    p: ThemePalette,
) {
    let mut open_issue = false;
    let mut open_logs = false;
    let mut open_repo = false;

    // 1. Identity first: users open About mainly to check the version.
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((icon.id(), Vec2::splat(56.0))));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(s.common.app_title)
                        .strong()
                        .size(22.0)
                        .color(p.on_surface),
                );
                ui.label(RichText::new(s.about.tagline).color(p.muted));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!(
                        "{} v{}",
                        s.about.version_label,
                        crate::updater::current_version()
                    ))
                    .strong()
                    .color(p.primary_variant),
                );
            });
        });
    });

    // 2. Feedback: say where to report and what to include, then offer both
    //    the issue tracker and the exact log folder in one glance.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.about.section_feedback, p);
    ui.add(egui::Label::new(RichText::new(s.about.feedback_hint).color(p.on_surface)).wrap());
    ui.add_space(ITEM_GAP);
    ui.horizontal_wrapped(|ui| {
        if secondary_button(ui, s.about.report_issue, p).clicked() {
            open_issue = true;
        }
        if secondary_button(ui, s.about.open_logs, p).clicked() {
            open_logs = true;
        }
    });
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(s.about.log_folder_label)
                .small()
                .color(p.muted),
        );
        ui.label(
            RichText::new(logs_dir.display().to_string())
                .small()
                .color(p.on_surface),
        );
    });

    // 3. Project and attribution.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.about.section_project, p);
    egui::Grid::new("set_about_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(RichText::new(s.about.repository).color(p.muted));
            ui.horizontal(|ui| {
                ui.label(RichText::new(REPO_URL).color(p.on_surface));
                if secondary_button(ui, s.about.open_repository, p).clicked() {
                    open_repo = true;
                }
            });
            ui.end_row();

            ui.label(RichText::new(s.about.author).color(p.muted));
            ui.label(RichText::new(AUTHOR).color(p.on_surface));
            ui.end_row();

            ui.label(RichText::new(s.about.upstream).color(p.muted));
            ui.label(RichText::new(UPSTREAM).color(p.on_surface));
            ui.end_row();

            ui.label(RichText::new(s.about.license).color(p.muted));
            ui.label(RichText::new(LICENSE).color(p.on_surface));
            ui.end_row();
        });

    if open_issue {
        open_link(ISSUES_URL, draft, s);
    }
    if open_repo {
        open_link(REPO_URL, draft, s);
    }
    if open_logs {
        let result = std::fs::create_dir_all(logs_dir)
            .map_err(|e| e.to_string())
            .and_then(|()| abdm_win::shell::open_folder(logs_dir).map_err(|e| e.to_string()));
        match result {
            Ok(()) => draft.feedback = None,
            Err(e) => {
                draft.feedback = Some((false, s.fmt_about_open_failed(&e)));
            }
        }
    }
}
