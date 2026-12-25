use std::collections::HashMap;

use abdm_core::{
    validate_http_url, DownloadCredentials, DownloadId, DownloadItem, HlsDownloadCredentials,
    HttpDownloadCredentials,
};
use abdm_engine::DownloadManager;
use egui::RichText;

use super::super::widgets::{
    card_frame, form_error_label, primary_button, secondary_button, secondary_button_enabled,
};
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(in crate::gui) struct LinkEditorLoadResult {
    pub id: DownloadId,
    pub result: Result<Option<DownloadCredentials>, String>,
    pub populate_draft: bool,
}

pub(in crate::gui) struct LinkEditorSaveResult {
    pub id: DownloadId,
    pub result: Result<DownloadCredentials, String>,
}

pub(super) enum LinkEditorAction {
    ToggleExpand(DownloadId),
    OpenSourcePage(String),
    Apply {
        id: DownloadId,
        resume_after: bool,
    },
    Cancel(DownloadId),
}

#[derive(Default)]
pub(super) struct LinkEditorState {
    pub expanded: bool,
    pub focus_url_requested: bool,
    pub prefetched: bool,
    pub loading: bool,
    pub saving: bool,
    pub dirty: bool,
    pub base_credentials: Option<DownloadCredentials>,
    pub url_draft: String,
    pub headers_draft: String,
    pub submit_error: Option<String>,
}

impl LinkEditorState {
    pub fn download_page(&self) -> Option<&str> {
        self.base_credentials
            .as_ref()
            .and_then(|c| c.download_page())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn apply_loaded(&mut self, creds: DownloadCredentials, populate_draft: bool) {
        self.loading = false;
        self.prefetched = true;
        self.submit_error = None;
        if populate_draft || !self.dirty {
            self.url_draft = creds.link().to_string();
            self.headers_draft = format_headers_text(creds.headers());
            self.dirty = false;
        }
        self.base_credentials = Some(creds);
    }

    pub fn apply_load_error(&mut self, err: String) {
        self.loading = false;
        self.prefetched = true;
        if self.expanded {
            self.submit_error = Some(err);
        }
    }

    pub fn apply_saved(&mut self, creds: DownloadCredentials) {
        self.saving = false;
        self.submit_error = None;
        self.url_draft = creds.link().to_string();
        self.headers_draft = format_headers_text(creds.headers());
        self.base_credentials = Some(creds);
        self.dirty = false;
        self.expanded = false;
        self.focus_url_requested = false;
    }

    pub fn apply_save_error(&mut self, err: String) {
        self.saving = false;
        self.submit_error = Some(err);
    }

    pub fn collapse(&mut self) {
        self.expanded = false;
        self.focus_url_requested = false;
        self.submit_error = None;
        self.dirty = false;
        if let Some(base) = &self.base_credentials {
            self.url_draft = base.link().to_string();
            self.headers_draft = format_headers_text(base.headers());
        }
    }
}

pub(super) fn format_headers_text(headers: Option<&HashMap<String, String>>) -> String {
    let Some(map) = headers else {
        return String::new();
    };
    let mut pairs: Vec<(&String, &String)> = map.iter().collect();
    pairs.sort_by_key(|(a, _)| *a);
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn parse_headers_text(headers_text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in headers_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = parse_header_arg(trimmed) {
            map.insert(k, v);
        }
    }
    map
}

pub(super) fn validate_link_editor_draft(
    url: &str,
    headers_text: &str,
    s: &Strings,
) -> Vec<&'static str> {
    let mut errs = Vec::new();
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        errs.push(s.add_dialog.err_url_empty);
    } else if validate_http_url(trimmed_url).is_err() {
        errs.push(s.add_dialog.err_url_invalid);
    }
    for line in headers_text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && parse_header_arg(trimmed).is_none() {
            errs.push(s.add_dialog.err_header_invalid);
            break;
        }
    }
    errs
}

/// Builds updated credentials preserving untouched `username`, `password`,
/// `download_page`, and `user_agent` fields unless headers override `User-Agent`.
pub(super) fn build_updated_credentials(
    base: &DownloadCredentials,
    new_url: &str,
    headers_text: &str,
) -> DownloadCredentials {
    let link = new_url.trim().to_string();
    let parsed_headers = parse_headers_text(headers_text);
    let ua_override = parsed_headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.trim().to_string());
    let user_agent = match ua_override {
        Some(ua) => (!ua.is_empty()).then_some(ua),
        None => base.user_agent().map(ToString::to_string),
    };
    let headers = (!parsed_headers.is_empty()).then_some(parsed_headers);
    let username = base.username().map(ToString::to_string);
    let password = base.password().map(ToString::to_string);
    let download_page = base.download_page().map(ToString::to_string);

    match base {
        DownloadCredentials::Http(_) => DownloadCredentials::Http(HttpDownloadCredentials {
            link,
            headers,
            username,
            password,
            download_page,
            user_agent,
        }),
        DownloadCredentials::Hls(_) => DownloadCredentials::Hls(HlsDownloadCredentials {
            link,
            headers,
            username,
            password,
            download_page,
            user_agent,
        }),
    }
}

/// Applies updated credentials to `DownloadManager`, pausing and resuming active
/// HLS jobs around `update_credentials` when the link changes because
/// `HlsDownloadJob::update_item` does not auto-restart active streams.
pub(super) async fn apply_credentials_update(
    mgr: &DownloadManager,
    id: DownloadId,
    old_link: &str,
    credentials: DownloadCredentials,
    resume_after: bool,
) -> Result<DownloadItem, String> {
    let is_hls = matches!(credentials, DownloadCredentials::Hls(_));
    let was_active = mgr.get_job_status(id).is_some_and(|st| st.is_active());
    let link_changed = old_link != credentials.link();
    let restart_hls = is_hls && was_active && link_changed;

    if restart_hls {
        mgr.pause(id).await.map_err(|e| format!("{e}"))?;
    }

    let updated = mgr
        .update_credentials(id, credentials)
        .await
        .map_err(|e| format!("{e}"))?;

    let should_resume = restart_hls
        || (resume_after && !mgr.get_job_status(id).is_some_and(|st| st.is_active()));
    if should_resume {
        mgr.resume(id).await.map_err(|e| format!("{e}"))?;
    }

    Ok(updated)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_link_row(
    ui: &mut egui::Ui,
    id: DownloadId,
    current_link: &str,
    has_error: bool,
    editor: &LinkEditorState,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<LinkEditorAction>,
) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let toggle_resp = if editor.expanded {
                secondary_button(ui, s.progress.hide_editor, p)
            } else if has_error {
                primary_button(ui, s.progress.edit_link, true, p)
            } else {
                secondary_button(ui, s.progress.edit_link, p)
            };
            if toggle_resp.clicked() {
                actions.push(LinkEditorAction::ToggleExpand(id));
            }

            if let Some(page) = editor.download_page() {
                if secondary_button(ui, s.progress.open_source_page, p)
                    .on_hover_text(page)
                    .clicked()
                {
                    actions.push(LinkEditorAction::OpenSourcePage(page.to_string()));
                }
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(RichText::new(current_link).small().color(p.muted)).truncate(),
                )
                .on_hover_text(current_link);
            });
        });
    });
}

pub(super) fn render_inline_link_editor(
    ui: &mut egui::Ui,
    id: DownloadId,
    editor: &mut LinkEditorState,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<LinkEditorAction>,
) {
    ui.add_space(6.0);
    card_frame(p).show(ui, |ui| {
        if editor.loading && editor.base_credentials.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(s.progress.loading_credentials)
                        .small()
                        .color(p.muted),
                );
            });
            return;
        }

        ui.label(RichText::new(s.progress.url_label).small().color(p.muted));
        let url_resp = ui.add(
            egui::TextEdit::singleline(&mut editor.url_draft)
                .id(egui::Id::new(("prog_link_url", id)))
                .desired_width(f32::INFINITY)
                .hint_text(s.add_dialog.url_placeholder),
        );
        if editor.focus_url_requested {
            url_resp.request_focus();
            editor.focus_url_requested = false;
        }
        if url_resp.changed() {
            editor.dirty = true;
            editor.submit_error = None;
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new(s.progress.headers_label)
                .small()
                .color(p.muted),
        );
        egui::ScrollArea::vertical()
            .id_salt(("prog_link_headers_scroll", id))
            .max_height(88.0)
            .show(ui, |ui| {
                let hdr_resp = ui.add(
                    egui::TextEdit::multiline(&mut editor.headers_draft)
                        .id(egui::Id::new(("prog_link_headers", id)))
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text(s.progress.headers_placeholder),
                );
                if hdr_resp.changed() {
                    editor.dirty = true;
                    editor.submit_error = None;
                }
            });

        let validation_errors =
            validate_link_editor_draft(&editor.url_draft, &editor.headers_draft, s);
        if !validation_errors.is_empty() || editor.submit_error.is_some() {
            ui.add_space(4.0);
            for err in &validation_errors {
                form_error_label(ui, err, p);
            }
            if let Some(err) = &editor.submit_error {
                form_error_label(ui, err, p);
            }
        }

        ui.add_space(8.0);
        let can_submit = validation_errors.is_empty()
            && editor.base_credentials.is_some()
            && !editor.loading
            && !editor.saving;
        ui.horizontal(|ui| {
            if primary_button(ui, s.progress.apply_and_resume, can_submit, p).clicked() {
                actions.push(LinkEditorAction::Apply {
                    id,
                    resume_after: true,
                });
            }
            if secondary_button_enabled(ui, s.progress.apply, can_submit, p).clicked() {
                actions.push(LinkEditorAction::Apply {
                    id,
                    resume_after: false,
                });
            }
            if secondary_button_enabled(ui, s.progress.cancel, !editor.saving, p).clicked() {
                actions.push(LinkEditorAction::Cancel(id));
            }
            if editor.saving {
                ui.spinner();
                ui.label(RichText::new(s.progress.saving).small().color(p.muted));
            } else if editor.loading {
                ui.spinner();
                ui.label(
                    RichText::new(s.progress.loading_credentials)
                        .small()
                        .color(p.muted),
                );
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use abdm_core::{
        DownloadItemContext, DownloadSettings, FilePartListStorage, HttpDownloadItem,
        NewDownloadItemProps, OnDuplicateStrategy, PartListStorage, Parts, RangedPart,
        StoragePaths, TransactionalFileSaver,
    };
    use abdm_engine::{DownloadManagerConfig, HttpClientConfig};
    use std::time::Duration;

    #[test]
    fn format_headers_sorts_deterministically() {
        let mut map = HashMap::new();
        map.insert("Referer".to_string(), "https://origin.test/page".to_string());
        map.insert("Cookie".to_string(), "sid=abc".to_string());
        map.insert("Authorization".to_string(), "Bearer tok".to_string());

        assert_eq!(
            format_headers_text(Some(&map)),
            "Authorization: Bearer tok\nCookie: sid=abc\nReferer: https://origin.test/page"
        );
        assert_eq!(format_headers_text(None), "");
    }

    #[test]
    fn validate_draft_rejects_empty_and_invalid_url_and_bad_headers() {
        let s = Locale::En.strings();

        assert_eq!(
            validate_link_editor_draft("   ", "", s),
            vec![s.add_dialog.err_url_empty]
        );
        assert_eq!(
            validate_link_editor_draft("ftp://example.com/file.bin", "", s),
            vec![s.add_dialog.err_url_invalid]
        );
        assert_eq!(
            validate_link_editor_draft("https://example.com/file.bin", "BadHeaderLine", s),
            vec![s.add_dialog.err_header_invalid]
        );
        assert!(validate_link_editor_draft(
            "https://example.com/file.bin",
            "Cookie: a=1\n\nReferer: https://example.com",
            s
        )
        .is_empty());
    }

    #[test]
    fn build_updated_credentials_preserves_untouched_fields_and_ua_override() {
        let base = DownloadCredentials::Http(HttpDownloadCredentials {
            link: "https://old.example/file.zip".to_string(),
            headers: Some(HashMap::from([(
                "Cookie".to_string(),
                "old=1".to_string(),
            )])),
            username: Some("alice".to_string()),
            password: Some("secret".to_string()),
            download_page: Some("https://source.example/downloads".to_string()),
            user_agent: Some("OriginalUA/1.0".to_string()),
        });

        let preserved = build_updated_credentials(
            &base,
            "  https://new.example/file.zip  ",
            "Cookie: fresh=2\nReferer: https://source.example/",
        );
        match &preserved {
            DownloadCredentials::Http(c) => {
                assert_eq!(c.link, "https://new.example/file.zip");
                assert_eq!(c.username.as_deref(), Some("alice"));
                assert_eq!(c.password.as_deref(), Some("secret"));
                assert_eq!(
                    c.download_page.as_deref(),
                    Some("https://source.example/downloads")
                );
                assert_eq!(c.user_agent.as_deref(), Some("OriginalUA/1.0"));
                let hdrs = c.headers.as_ref().expect("headers present");
                assert_eq!(hdrs.get("Cookie").map(String::as_str), Some("fresh=2"));
                assert_eq!(
                    hdrs.get("Referer").map(String::as_str),
                    Some("https://source.example/")
                );
            }
            DownloadCredentials::Hls(_) => panic!("expected Http variant"),
        }

        let overridden = build_updated_credentials(
            &base,
            "https://new.example/file.zip",
            "user-agent: CustomUA/2.0\nCookie: fresh=3",
        );
        assert_eq!(overridden.user_agent(), Some("CustomUA/2.0"));
        assert_eq!(overridden.username(), Some("alice"));
        assert_eq!(overridden.password(), Some("secret"));
        assert_eq!(
            overridden.download_page(),
            Some("https://source.example/downloads")
        );
    }

    #[test]
    fn build_updated_credentials_preserves_hls_variant() {
        let base = DownloadCredentials::Hls(HlsDownloadCredentials {
            link: "https://old.example/index.m3u8".to_string(),
            headers: None,
            username: Some("u".to_string()),
            password: Some("p".to_string()),
            download_page: Some("https://watch.example/1".to_string()),
            user_agent: Some("StreamUA".to_string()),
        });
        let updated = build_updated_credentials(&base, "https://new.example/index.m3u8", "");
        assert!(matches!(updated, DownloadCredentials::Hls(_)));
        assert_eq!(updated.link(), "https://new.example/index.m3u8");
        assert_eq!(updated.username(), Some("u"));
        assert_eq!(updated.password(), Some("p"));
        assert_eq!(updated.download_page(), Some("https://watch.example/1"));
        assert_eq!(updated.user_agent(), Some("StreamUA"));
        assert!(updated.headers().is_none());
    }

    #[test]
    fn link_editor_state_transitions_preserve_dirty_draft_and_reset_on_cancel() {
        let creds = DownloadCredentials::Http(HttpDownloadCredentials {
            link: "https://example.com/a.bin".to_string(),
            headers: Some(HashMap::from([("X-Token".to_string(), "1".to_string())])),
            username: None,
            password: None,
            download_page: Some("https://example.com/page".to_string()),
            user_agent: None,
        });

        let mut state = LinkEditorState::default();
        assert!(!state.expanded);
        assert!(state.download_page().is_none());

        state.apply_loaded(creds.clone(), true);
        assert_eq!(state.url_draft, "https://example.com/a.bin");
        assert_eq!(state.headers_draft, "X-Token: 1");
        assert_eq!(state.download_page(), Some("https://example.com/page"));

        state.expanded = true;
        state.url_draft = "https://example.com/edited.bin".to_string();
        state.dirty = true;

        // Background prefetch without populate_draft must not clobber dirty edits.
        state.apply_loaded(creds.clone(), false);
        assert_eq!(state.url_draft, "https://example.com/edited.bin");

        // Cancel collapses and restores saved draft.
        state.collapse();
        assert!(!state.expanded);
        assert!(!state.dirty);
        assert_eq!(state.url_draft, "https://example.com/a.bin");
    }

    #[test]
    fn apply_credentials_update_keeps_partial_progress_and_untouched_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let paths = StoragePaths::new(tmp.path().join("data"));
            paths.ensure_dirs().unwrap();
            let part_store =
                FilePartListStorage::new(paths.parts_dir(), TransactionalFileSaver::new());
            let manager = DownloadManager::from_config(DownloadManagerConfig {
                storage_paths: paths,
                settings: DownloadSettings::default(),
                http_config: HttpClientConfig::default(),
                retry_base_delay: Duration::from_millis(50),
            })
            .unwrap();
            manager.boot().await.unwrap();

            let mut item = HttpDownloadItem::from_credentials(
                HttpDownloadCredentials {
                    link: "https://expired.example/archive.bin".to_string(),
                    headers: Some(HashMap::from([("Cookie".to_string(), "old=1".to_string())])),
                    username: Some("user1".to_string()),
                    password: Some("pass1".to_string()),
                    download_page: Some("https://source.example/item".to_string()),
                    user_agent: Some("SavedUA/1.0".to_string()),
                },
                0,
                tmp.path().join("downloads").to_string_lossy().to_string(),
                "archive.bin",
            );
            item.content_length = 4096;

            let id = manager
                .add_download(NewDownloadItemProps {
                    download_item: DownloadItem::Http(item),
                    on_duplicate_strategy: OnDuplicateStrategy::Override,
                    extra_config: None,
                    context: DownloadItemContext::default(),
                })
                .await
                .unwrap();

            // Shutdown first manager, seed persisted partial bytes, then reboot so
            // the job loads the partial progress from storage.
            manager.shutdown().await.unwrap();
            let partial = Parts::Ranged {
                list: vec![RangedPart::with_current(0, Some(4095), 1024)],
            };
            part_store.set_parts(id, &partial).await.unwrap();

            let manager = DownloadManager::from_config(DownloadManagerConfig {
                storage_paths: StoragePaths::new(tmp.path().join("data")),
                settings: DownloadSettings::default(),
                http_config: HttpClientConfig::default(),
                retry_base_delay: Duration::from_millis(50),
            })
            .unwrap();
            manager.boot().await.unwrap();

            let loaded = manager.get_download(id).await.unwrap().unwrap();
            let base = loaded.credentials();
            let updated_creds = build_updated_credentials(
                &base,
                "https://refreshed.example/archive.bin",
                "Cookie: fresh=2\nReferer: https://source.example/item",
            );

            let updated = apply_credentials_update(
                &manager,
                id,
                base.link(),
                updated_creds,
                false,
            )
            .await
            .unwrap();

            assert_eq!(updated.link(), "https://refreshed.example/archive.bin");
            assert_eq!(updated.username(), Some("user1"));
            assert_eq!(updated.password(), Some("pass1"));
            assert_eq!(updated.download_page(), Some("https://source.example/item"));
            assert_eq!(updated.user_agent(), Some("SavedUA/1.0"));
            assert_eq!(
                updated
                    .headers()
                    .and_then(|h| h.get("Cookie"))
                    .map(String::as_str),
                Some("fresh=2")
            );

            // Partial bytes must remain intact.
            let saved_parts = part_store.get_parts(id).await.unwrap().unwrap();
            match saved_parts {
                Parts::Ranged { list } => {
                    assert_eq!(list.len(), 1);
                    assert_eq!(list[0].current, 1024);
                }
                _ => panic!("expected ranged parts"),
            }

            manager.shutdown().await.unwrap();
        });
    }

    #[test]
    fn link_row_and_inline_editor_render_cleanly_in_headless_egui() {
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let s = Locale::En.strings();
        let mut editor = LinkEditorState::default();
        editor.apply_loaded(
            DownloadCredentials::Http(HttpDownloadCredentials {
                link: "https://example.com/file.bin".to_string(),
                headers: Some(HashMap::from([("Cookie".to_string(), "a=1".to_string())])),
                username: None,
                password: None,
                download_page: Some("https://example.com/source".to_string()),
                user_agent: None,
            }),
            true,
        );
        editor.expanded = true;
        editor.url_draft = "not-a-valid-url".to_string();
        let mut actions = Vec::new();

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_link_row(
                    ui,
                    1,
                    "https://example.com/file.bin",
                    true,
                    &editor,
                    s,
                    p,
                    &mut actions,
                );
                render_inline_link_editor(ui, 1, &mut editor, s, p, &mut actions);
            });
        });

        assert!(actions.is_empty());
        assert!(!validate_link_editor_draft(&editor.url_draft, &editor.headers_draft, s).is_empty());
    }
}
