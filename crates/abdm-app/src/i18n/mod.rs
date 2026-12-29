pub mod catalog;
mod en;
mod format;
pub mod locale;
mod zh_cn;

pub use catalog::Strings;
pub use format::BatchAddKind;
pub use locale::{LanguagePref, Locale};

/// Returns the static string catalog for the given resolved locale.
#[cfg(test)]
pub const fn get(locale: Locale) -> &'static Strings {
    locale.strings()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_non_empty(field: &str, value: &str) {
        assert!(
            !value.trim().is_empty(),
            "i18n field '{field}' must not be empty or whitespace"
        );
    }

    fn verify_catalog_populated(s: &Strings) {
        // Common
        assert_non_empty("common.app_title", s.common.app_title);
        assert_non_empty("common.lang_system", s.common.lang_system);
        assert_non_empty("common.theme_system", s.common.theme_system);
        assert_non_empty("common.theme_dark", s.common.theme_dark);
        assert_non_empty("common.theme_light", s.common.theme_light);
        assert_non_empty("common.theme_obsidian", s.common.theme_obsidian);
        assert_non_empty("common.theme_deep_ocean", s.common.theme_deep_ocean);
        assert_non_empty("common.browse", s.common.browse);
        assert_non_empty("common.register", s.common.register);
        assert_non_empty("common.unregister", s.common.unregister);
        assert_non_empty("common.yes", s.common.yes);
        assert_non_empty("common.no", s.common.no);
        assert_non_empty("common.none", s.common.none);
        assert_non_empty("common.unknown", s.common.unknown);
        for (i, d) in s.common.days_short.iter().enumerate() {
            assert_non_empty(&format!("common.days_short[{i}]"), d);
        }

        // Toolbar
        assert_non_empty("toolbar.add_url", s.toolbar.add_url);
        assert_non_empty("toolbar.resume", s.toolbar.resume);
        assert_non_empty("toolbar.pause", s.toolbar.pause);
        assert_non_empty("toolbar.resume_all", s.toolbar.resume_all);
        assert_non_empty("toolbar.pause_all", s.toolbar.pause_all);
        assert_non_empty("toolbar.delete", s.toolbar.delete);
        assert_non_empty("toolbar.actions", s.toolbar.actions);
        assert_non_empty("toolbar.actions_tooltip", s.toolbar.actions_tooltip);
        assert_non_empty("toolbar.move_to_queue", s.toolbar.move_to_queue);
        assert_non_empty("toolbar.remove_from_queue", s.toolbar.remove_from_queue);
        assert_non_empty("toolbar.settings", s.toolbar.settings);
        assert_non_empty("toolbar.search_placeholder", s.toolbar.search_placeholder);
        assert_non_empty("toolbar.clear_search", s.toolbar.clear_search);
        assert_non_empty("toolbar.clear", s.toolbar.clear);
        assert_non_empty("toolbar.bridge_off", s.toolbar.bridge_off);
        assert_non_empty(
            "toolbar.bridge_tooltip_online",
            s.toolbar.bridge_tooltip_online,
        );
        assert_non_empty(
            "toolbar.bridge_tooltip_offline",
            s.toolbar.bridge_tooltip_offline,
        );

        // Sidebar
        assert_non_empty("sidebar.section_downloads", s.sidebar.section_downloads);
        assert_non_empty("sidebar.section_queues", s.sidebar.section_queues);
        assert_non_empty("sidebar.section_categories", s.sidebar.section_categories);
        assert_non_empty("sidebar.all", s.sidebar.all);
        assert_non_empty("sidebar.downloading", s.sidebar.downloading);
        assert_non_empty("sidebar.finished", s.sidebar.finished);
        assert_non_empty("sidebar.paused", s.sidebar.paused);
        assert_non_empty("sidebar.error", s.sidebar.error);
        assert_non_empty("sidebar.new_item", s.sidebar.new_item);
        assert_non_empty("sidebar.running", s.sidebar.running);
        assert_non_empty(
            "sidebar.manage_queue_tooltip",
            s.sidebar.manage_queue_tooltip,
        );
        assert_non_empty(
            "sidebar.new_category_tooltip",
            s.sidebar.new_category_tooltip,
        );
        assert_non_empty("sidebar.start_queue", s.sidebar.start_queue);
        assert_non_empty("sidebar.stop_queue", s.sidebar.stop_queue);
        assert_non_empty("sidebar.manage_queue", s.sidebar.manage_queue);
        assert_non_empty("sidebar.edit_category", s.sidebar.edit_category);
        assert_non_empty("sidebar.delete_category", s.sidebar.delete_category);
        assert_non_empty(
            "sidebar.queue_actions_tooltip",
            s.sidebar.queue_actions_tooltip,
        );
        assert_non_empty(
            "sidebar.category_actions_tooltip",
            s.sidebar.category_actions_tooltip,
        );

        // Table
        assert_non_empty("table.col_name", s.table.col_name);
        assert_non_empty("table.col_size", s.table.col_size);
        assert_non_empty("table.col_progress", s.table.col_progress);
        assert_non_empty("table.col_speed", s.table.col_speed);
        assert_non_empty("table.col_time_left", s.table.col_time_left);
        assert_non_empty("table.col_status", s.table.col_status);
        assert_non_empty("table.col_added", s.table.col_added);
        assert_non_empty("table.col_category", s.table.col_category);
        assert_non_empty("table.sort_asc", s.table.sort_asc);
        assert_non_empty("table.sort_desc", s.table.sort_desc);
        assert_non_empty("table.status_downloading", s.table.status_downloading);
        assert_non_empty("table.status_resuming", s.table.status_resuming);
        assert_non_empty("table.status_preparing", s.table.status_preparing);
        assert_non_empty("table.status_retrying", s.table.status_retrying);
        assert_non_empty("table.status_waiting", s.table.status_waiting);
        assert_non_empty(
            "table.status_waiting_in_queue",
            s.table.status_waiting_in_queue,
        );
        assert_non_empty("table.status_paused", s.table.status_paused);
        assert_non_empty("table.status_added", s.table.status_added);
        assert_non_empty("table.status_error", s.table.status_error);
        assert_non_empty("table.status_finished", s.table.status_finished);
        assert_non_empty("table.status_idle", s.table.status_idle);
        assert_non_empty("table.menu_resume", s.table.menu_resume);
        assert_non_empty("table.menu_pause", s.table.menu_pause);
        assert_non_empty("table.menu_open_file", s.table.menu_open_file);
        assert_non_empty("table.menu_show_in_folder", s.table.menu_show_in_folder);
        assert_non_empty("table.menu_verify_checksum", s.table.menu_verify_checksum);
        assert_non_empty("table.menu_copy_link", s.table.menu_copy_link);
        assert_non_empty("table.menu_edit_link", s.table.menu_edit_link);
        assert_non_empty("table.menu_details", s.table.menu_details);
        assert_non_empty("table.menu_move_up", s.table.menu_move_up);
        assert_non_empty("table.menu_move_down", s.table.menu_move_down);
        assert_non_empty("table.menu_reset", s.table.menu_reset);
        assert_non_empty("table.menu_delete", s.table.menu_delete);

        // Status bar & empty states
        assert_non_empty("status_bar.speed", s.status_bar.speed);
        assert_non_empty("status_bar.active", s.status_bar.active);
        assert_non_empty("status_bar.items", s.status_bar.items);
        assert_non_empty("status_bar.limit", s.status_bar.limit);
        assert_non_empty("status_bar.unlimited", s.status_bar.unlimited);
        assert_non_empty("status_bar.limit_tooltip", s.status_bar.limit_tooltip);
        assert_non_empty("status_bar.dismiss_toast", s.status_bar.dismiss_toast);
        assert_non_empty("empty.no_downloads_title", s.empty.no_downloads_title);
        assert_non_empty("empty.no_downloads_desc", s.empty.no_downloads_desc);
        assert_non_empty("empty.no_downloads_cta", s.empty.no_downloads_cta);
        assert_non_empty("empty.no_matches_title", s.empty.no_matches_title);
        assert_non_empty("empty.no_matches_desc", s.empty.no_matches_desc);
        assert_non_empty("empty.no_matches_cta", s.empty.no_matches_cta);

        // Add dialog
        assert_non_empty("add_dialog.title", s.add_dialog.title);
        assert_non_empty("add_dialog.url", s.add_dialog.url);
        assert_non_empty("add_dialog.url_placeholder", s.add_dialog.url_placeholder);
        assert_non_empty("add_dialog.probe", s.add_dialog.probe);
        assert_non_empty("add_dialog.probing", s.add_dialog.probing);
        assert_non_empty("add_dialog.filename", s.add_dialog.filename);
        assert_non_empty(
            "add_dialog.filename_placeholder",
            s.add_dialog.filename_placeholder,
        );
        assert_non_empty("add_dialog.folder", s.add_dialog.folder);
        assert_non_empty("add_dialog.browse", s.add_dialog.browse);
        assert_non_empty("add_dialog.category", s.add_dialog.category);
        assert_non_empty("add_dialog.queue", s.add_dialog.queue);
        assert_non_empty("add_dialog.threads", s.add_dialog.threads);
        assert_non_empty("add_dialog.advanced_show", s.add_dialog.advanced_show);
        assert_non_empty("add_dialog.advanced_hide", s.add_dialog.advanced_hide);
        assert_non_empty("add_dialog.headers", s.add_dialog.headers);
        assert_non_empty(
            "add_dialog.headers_placeholder",
            s.add_dialog.headers_placeholder,
        );
        assert_non_empty("add_dialog.download_page", s.add_dialog.download_page);
        assert_non_empty(
            "add_dialog.download_page_placeholder",
            s.add_dialog.download_page_placeholder,
        );
        assert_non_empty("add_dialog.checksum", s.add_dialog.checksum);
        assert_non_empty(
            "add_dialog.checksum_placeholder",
            s.add_dialog.checksum_placeholder,
        );
        assert_non_empty("add_dialog.speed_limit_kbps", s.add_dialog.speed_limit_kbps);
        assert_non_empty("add_dialog.speed_limit_hint", s.add_dialog.speed_limit_hint);
        assert_non_empty(
            "add_dialog.duplicate_strategy",
            s.add_dialog.duplicate_strategy,
        );
        assert_non_empty("add_dialog.dup_add_number", s.add_dialog.dup_add_number);
        assert_non_empty("add_dialog.dup_override", s.add_dialog.dup_override);
        assert_non_empty("add_dialog.dup_abort", s.add_dialog.dup_abort);
        assert_non_empty("add_dialog.is_hls", s.add_dialog.is_hls);
        assert_non_empty("add_dialog.start_now", s.add_dialog.start_now);
        assert_non_empty("add_dialog.add_to_queue", s.add_dialog.add_to_queue);
        assert_non_empty("add_dialog.add_paused", s.add_dialog.add_paused);
        assert_non_empty("add_dialog.cancel", s.add_dialog.cancel);
        assert_non_empty("add_dialog.err_url_empty", s.add_dialog.err_url_empty);
        assert_non_empty("add_dialog.err_url_invalid", s.add_dialog.err_url_invalid);
        assert_non_empty("add_dialog.err_folder_empty", s.add_dialog.err_folder_empty);
        assert_non_empty(
            "add_dialog.err_header_invalid",
            s.add_dialog.err_header_invalid,
        );
        assert_non_empty(
            "add_dialog.err_checksum_invalid",
            s.add_dialog.err_checksum_invalid,
        );
        assert_non_empty(
            "add_dialog.hint_auto_filename",
            s.add_dialog.hint_auto_filename,
        );
        assert_non_empty("add_dialog.tab_single", s.add_dialog.tab_single);
        assert_non_empty("add_dialog.tab_multi", s.add_dialog.tab_multi);
        assert_non_empty("add_dialog.tab_wildcard", s.add_dialog.tab_wildcard);
        assert_non_empty("add_dialog.import_from_file", s.add_dialog.import_from_file);
        assert_non_empty(
            "add_dialog.import_dialog_title",
            s.add_dialog.import_dialog_title,
        );
        assert_non_empty(
            "add_dialog.import_filter_text",
            s.add_dialog.import_filter_text,
        );
        assert_non_empty("add_dialog.paste_urls", s.add_dialog.paste_urls);
        assert_non_empty("add_dialog.clear_list", s.add_dialog.clear_list);
        assert_non_empty("add_dialog.undo_clear", s.add_dialog.undo_clear);
        assert_non_empty("add_dialog.select_all", s.add_dialog.select_all);
        assert_non_empty("add_dialog.select_none", s.add_dialog.select_none);
        assert_non_empty(
            "add_dialog.bulk_settings_heading",
            s.add_dialog.bulk_settings_heading,
        );
        assert_non_empty("add_dialog.shared_folder", s.add_dialog.shared_folder);
        assert_non_empty("add_dialog.shared_category", s.add_dialog.shared_category);
        assert_non_empty("add_dialog.shared_queue", s.add_dialog.shared_queue);
        assert_non_empty("add_dialog.col_filename", s.add_dialog.col_filename);
        assert_non_empty("add_dialog.col_url", s.add_dialog.col_url);
        assert_non_empty("add_dialog.col_category", s.add_dialog.col_category);
        assert_non_empty("add_dialog.col_folder", s.add_dialog.col_folder);
        assert_non_empty(
            "add_dialog.remove_row_tooltip",
            s.add_dialog.remove_row_tooltip,
        );
        assert_non_empty(
            "add_dialog.row_invalid_url_tooltip",
            s.add_dialog.row_invalid_url_tooltip,
        );
        assert_non_empty(
            "add_dialog.row_empty_folder_tooltip",
            s.add_dialog.row_empty_folder_tooltip,
        );
        assert_non_empty(
            "add_dialog.dup_strategy_hint_add_number",
            s.add_dialog.dup_strategy_hint_add_number,
        );
        assert_non_empty(
            "add_dialog.dup_strategy_hint_override",
            s.add_dialog.dup_strategy_hint_override,
        );
        assert_non_empty(
            "add_dialog.dup_strategy_hint_abort",
            s.add_dialog.dup_strategy_hint_abort,
        );
        assert_non_empty("add_dialog.empty_batch_hint", s.add_dialog.empty_batch_hint);
        assert_non_empty(
            "add_dialog.err_no_items_selected",
            s.add_dialog.err_no_items_selected,
        );
        assert_non_empty(
            "add_dialog.err_batch_item_url_invalid",
            s.add_dialog.err_batch_item_url_invalid,
        );
        assert_non_empty(
            "add_dialog.err_batch_item_folder_empty",
            s.add_dialog.err_batch_item_folder_empty,
        );
        assert_non_empty(
            "add_dialog.err_import_no_valid_urls",
            s.add_dialog.err_import_no_valid_urls,
        );
        assert_non_empty(
            "add_dialog.err_clipboard_no_urls",
            s.add_dialog.err_clipboard_no_urls,
        );
        assert_non_empty("add_dialog.wildcard_pattern", s.add_dialog.wildcard_pattern);
        assert_non_empty(
            "add_dialog.wildcard_pattern_placeholder",
            s.add_dialog.wildcard_pattern_placeholder,
        );
        assert_non_empty(
            "add_dialog.wildcard_pattern_hint",
            s.add_dialog.wildcard_pattern_hint,
        );
        assert_non_empty(
            "add_dialog.wildcard_range_type",
            s.add_dialog.wildcard_range_type,
        );
        assert_non_empty(
            "add_dialog.wildcard_type_numeric",
            s.add_dialog.wildcard_type_numeric,
        );
        assert_non_empty(
            "add_dialog.wildcard_type_alphabetic",
            s.add_dialog.wildcard_type_alphabetic,
        );
        assert_non_empty("add_dialog.wildcard_start", s.add_dialog.wildcard_start);
        assert_non_empty("add_dialog.wildcard_end", s.add_dialog.wildcard_end);
        assert_non_empty("add_dialog.wildcard_padding", s.add_dialog.wildcard_padding);
        assert_non_empty(
            "add_dialog.wildcard_pad_auto",
            s.add_dialog.wildcard_pad_auto,
        );
        assert_non_empty(
            "add_dialog.wildcard_pad_none",
            s.add_dialog.wildcard_pad_none,
        );
        assert_non_empty(
            "add_dialog.wildcard_pad_fixed",
            s.add_dialog.wildcard_pad_fixed,
        );
        assert_non_empty(
            "add_dialog.wildcard_preview_heading",
            s.add_dialog.wildcard_preview_heading,
        );
        assert_non_empty(
            "add_dialog.wildcard_load_to_review",
            s.add_dialog.wildcard_load_to_review,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_pattern_empty",
            s.add_dialog.err_wildcard_pattern_empty,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_missing_token",
            s.add_dialog.err_wildcard_missing_token,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_invalid_start",
            s.add_dialog.err_wildcard_invalid_start,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_invalid_end",
            s.add_dialog.err_wildcard_invalid_end,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_reversed_range",
            s.add_dialog.err_wildcard_reversed_range,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_case_mismatch",
            s.add_dialog.err_wildcard_case_mismatch,
        );
        assert_non_empty(
            "add_dialog.err_wildcard_invalid_url",
            s.add_dialog.err_wildcard_invalid_url,
        );

        // Edit dialog
        assert_non_empty("edit_dialog.title", s.edit_dialog.title);
        assert_non_empty("edit_dialog.item_label", s.edit_dialog.item_label);
        assert_non_empty("edit_dialog.protocol_http", s.edit_dialog.protocol_http);
        assert_non_empty("edit_dialog.protocol_hls", s.edit_dialog.protocol_hls);
        assert_non_empty("edit_dialog.url", s.edit_dialog.url);
        assert_non_empty("edit_dialog.url_placeholder", s.edit_dialog.url_placeholder);
        assert_non_empty("edit_dialog.probe", s.edit_dialog.probe);
        assert_non_empty("edit_dialog.probing", s.edit_dialog.probing);
        assert_non_empty("edit_dialog.download_page", s.edit_dialog.download_page);
        assert_non_empty(
            "edit_dialog.download_page_placeholder",
            s.edit_dialog.download_page_placeholder,
        );
        assert_non_empty(
            "edit_dialog.open_download_page",
            s.edit_dialog.open_download_page,
        );
        assert_non_empty("edit_dialog.user_agent", s.edit_dialog.user_agent);
        assert_non_empty(
            "edit_dialog.user_agent_placeholder",
            s.edit_dialog.user_agent_placeholder,
        );
        assert_non_empty("edit_dialog.username", s.edit_dialog.username);
        assert_non_empty(
            "edit_dialog.username_placeholder",
            s.edit_dialog.username_placeholder,
        );
        assert_non_empty("edit_dialog.password", s.edit_dialog.password);
        assert_non_empty(
            "edit_dialog.password_placeholder",
            s.edit_dialog.password_placeholder,
        );
        assert_non_empty("edit_dialog.show_password", s.edit_dialog.show_password);
        assert_non_empty("edit_dialog.hide_password", s.edit_dialog.hide_password);
        assert_non_empty("edit_dialog.headers", s.edit_dialog.headers);
        assert_non_empty(
            "edit_dialog.headers_placeholder",
            s.edit_dialog.headers_placeholder,
        );
        assert_non_empty(
            "edit_dialog.capture_from_browser",
            s.edit_dialog.capture_from_browser,
        );
        assert_non_empty("edit_dialog.capture_stop", s.edit_dialog.capture_stop);
        assert_non_empty(
            "edit_dialog.capture_waiting_hint",
            s.edit_dialog.capture_waiting_hint,
        );
        assert_non_empty("edit_dialog.save", s.edit_dialog.save);
        assert_non_empty("edit_dialog.save_and_resume", s.edit_dialog.save_and_resume);
        assert_non_empty("edit_dialog.cancel", s.edit_dialog.cancel);
        assert_non_empty("edit_dialog.err_url_empty", s.edit_dialog.err_url_empty);
        assert_non_empty("edit_dialog.err_url_invalid", s.edit_dialog.err_url_invalid);
        assert_non_empty(
            "edit_dialog.err_header_invalid",
            s.edit_dialog.err_header_invalid,
        );
        assert_non_empty(
            "edit_dialog.err_protocol_mismatch_http",
            s.edit_dialog.err_protocol_mismatch_http,
        );
        assert_non_empty(
            "edit_dialog.err_protocol_mismatch_hls",
            s.edit_dialog.err_protocol_mismatch_hls,
        );
        assert_non_empty(
            "edit_dialog.err_completed_not_editable",
            s.edit_dialog.err_completed_not_editable,
        );

        // Progress
        assert_non_empty("progress.completed_heading", s.progress.completed_heading);
        assert_non_empty("progress.status", s.progress.status);
        assert_non_empty("progress.downloaded", s.progress.downloaded);
        assert_non_empty("progress.speed", s.progress.speed);
        assert_non_empty("progress.eta_elapsed", s.progress.eta_elapsed);
        assert_non_empty("progress.resume_support", s.progress.resume_support);
        assert_non_empty("progress.resume_yes", s.progress.resume_yes);
        assert_non_empty("progress.resume_no", s.progress.resume_no);
        assert_non_empty("progress.resume_unknown", s.progress.resume_unknown);
        assert_non_empty("progress.save_path", s.progress.save_path);
        assert_non_empty("progress.error_label", s.progress.error_label);
        assert_non_empty("progress.error_fix_hint", s.progress.error_fix_hint);
        assert_non_empty("progress.segments_title", s.progress.segments_title);
        assert_non_empty("progress.no_segments", s.progress.no_segments);
        assert_non_empty("progress.segment_completed", s.progress.segment_completed);
        assert_non_empty("progress.segment_receiving", s.progress.segment_receiving);
        assert_non_empty("progress.segment_connecting", s.progress.segment_connecting);
        assert_non_empty("progress.segment_canceled", s.progress.segment_canceled);
        assert_non_empty("progress.segment_idle", s.progress.segment_idle);
        assert_non_empty("progress.open_file", s.progress.open_file);
        assert_non_empty("progress.show_in_folder", s.progress.show_in_folder);
        assert_non_empty("progress.pause", s.progress.pause);
        assert_non_empty("progress.resume", s.progress.resume);
        assert_non_empty("progress.edit_link", s.progress.edit_link);
        assert_non_empty("progress.reset", s.progress.reset);
        assert_non_empty(
            "progress.reset_confirm_prompt",
            s.progress.reset_confirm_prompt,
        );
        assert_non_empty("progress.confirm_reset", s.progress.confirm_reset);
        assert_non_empty("progress.cancel", s.progress.cancel);
        assert_non_empty("progress.close", s.progress.close);

        // Settings
        assert_non_empty("settings.title", s.settings.title);
        assert_non_empty("settings.tab_general", s.settings.tab_general);
        assert_non_empty("settings.tab_download", s.settings.tab_download);
        assert_non_empty("settings.tab_network", s.settings.tab_network);
        assert_non_empty("settings.tab_browser", s.settings.tab_browser);
        assert_non_empty("settings.tab_windows", s.settings.tab_windows);
        assert_non_empty("settings.unsaved_banner", s.settings.unsaved_banner);
        assert_non_empty("settings.apply", s.settings.apply);
        assert_non_empty("settings.save", s.settings.save);
        assert_non_empty("settings.cancel", s.settings.cancel);
        assert_non_empty("settings.section_appearance", s.settings.section_appearance);
        assert_non_empty("settings.section_location", s.settings.section_location);
        assert_non_empty("settings.section_startup", s.settings.section_startup);
        assert_non_empty("settings.section_display", s.settings.section_display);
        assert_non_empty(
            "settings.section_notifications",
            s.settings.section_notifications,
        );
        assert_non_empty(
            "settings.section_concurrency",
            s.settings.section_concurrency,
        );
        assert_non_empty(
            "settings.section_file_handling",
            s.settings.section_file_handling,
        );
        assert_non_empty("settings.section_deletion", s.settings.section_deletion);
        assert_non_empty("settings.section_proxy", s.settings.section_proxy);
        assert_non_empty(
            "settings.section_speed_reliability",
            s.settings.section_speed_reliability,
        );
        assert_non_empty("settings.section_advanced", s.settings.section_advanced);
        assert_non_empty("settings.section_bridge", s.settings.section_bridge);
        assert_non_empty("settings.language", s.settings.language);
        assert_non_empty("settings.language_hint", s.settings.language_hint);
        assert_non_empty("settings.theme", s.settings.theme);
        assert_non_empty("settings.theme_hint", s.settings.theme_hint);
        assert_non_empty(
            "settings.default_folder_hint",
            s.settings.default_folder_hint,
        );
        assert_non_empty(
            "settings.show_progress_dialog",
            s.settings.show_progress_dialog,
        );
        assert_non_empty(
            "settings.show_completion_dialog",
            s.settings.show_completion_dialog,
        );
        assert_non_empty(
            "settings.show_completion_dialog_hint",
            s.settings.show_completion_dialog_hint,
        );
        assert_non_empty("settings.notification_sound", s.settings.notification_sound);
        assert_non_empty(
            "settings.notification_sound_hint",
            s.settings.notification_sound_hint,
        );
        assert_non_empty("settings.sound_success", s.settings.sound_success);
        assert_non_empty("settings.sound_error", s.settings.sound_error);
        assert_non_empty("settings.sound_general", s.settings.sound_general);
        assert_non_empty("settings.sound_placeholder", s.settings.sound_placeholder);
        assert_non_empty("settings.sound_test", s.settings.sound_test);
        assert_non_empty("settings.sound_invalid", s.settings.sound_invalid);
        assert_non_empty("settings.sound_filter_wav", s.settings.sound_filter_wav);
        assert_non_empty("settings.use_average_speed", s.settings.use_average_speed);
        assert_non_empty("settings.max_concurrent", s.settings.max_concurrent);
        assert_non_empty("settings.default_threads", s.settings.default_threads);
        assert_non_empty("settings.sparse_file", s.settings.sparse_file);
        assert_non_empty("settings.incomplete_suffix", s.settings.incomplete_suffix);
        assert_non_empty("settings.dynamic_part_split", s.settings.dynamic_part_split);
        assert_non_empty(
            "settings.delete_file_by_default",
            s.settings.delete_file_by_default,
        );
        assert_non_empty(
            "settings.delete_file_by_default_hint",
            s.settings.delete_file_by_default_hint,
        );
        assert_non_empty("settings.global_speed_limit", s.settings.global_speed_limit);
        assert_non_empty("settings.speed_limit_enable", s.settings.speed_limit_enable);
        assert_non_empty("settings.speed_limit_unit", s.settings.speed_limit_unit);
        assert_non_empty(
            "settings.speed_limit_invalid",
            s.settings.speed_limit_invalid,
        );
        assert_non_empty(
            "settings.default_folder_invalid",
            s.settings.default_folder_invalid,
        );
        assert_non_empty("settings.max_retries", s.settings.max_retries);
        assert_non_empty("settings.timeout_secs", s.settings.timeout_secs);
        assert_non_empty("settings.proxy_strategy", s.settings.proxy_strategy);
        assert_non_empty("settings.proxy_direct", s.settings.proxy_direct);
        assert_non_empty("settings.proxy_system", s.settings.proxy_system);
        assert_non_empty("settings.proxy_manual", s.settings.proxy_manual);
        assert_non_empty("settings.proxy_pac", s.settings.proxy_pac);
        assert_non_empty("settings.proxy_type", s.settings.proxy_type);
        assert_non_empty("settings.proxy_http", s.settings.proxy_http);
        assert_non_empty("settings.proxy_socks5", s.settings.proxy_socks5);
        assert_non_empty("settings.proxy_host_port", s.settings.proxy_host_port);
        assert_non_empty("settings.proxy_host_empty", s.settings.proxy_host_empty);
        assert_non_empty("settings.proxy_host_invalid", s.settings.proxy_host_invalid);
        assert_non_empty("settings.proxy_port_invalid", s.settings.proxy_port_invalid);
        assert_non_empty("settings.proxy_auth", s.settings.proxy_auth);
        assert_non_empty("settings.proxy_use_auth", s.settings.proxy_use_auth);
        assert_non_empty("settings.proxy_username", s.settings.proxy_username);
        assert_non_empty("settings.proxy_password", s.settings.proxy_password);
        assert_non_empty(
            "settings.proxy_username_required",
            s.settings.proxy_username_required,
        );
        assert_non_empty("settings.proxy_exclude", s.settings.proxy_exclude);
        assert_non_empty("settings.proxy_exclude_hint", s.settings.proxy_exclude_hint);
        assert_non_empty(
            "settings.proxy_system_pac_hint",
            s.settings.proxy_system_pac_hint,
        );
        assert_non_empty("settings.proxy_pac_url", s.settings.proxy_pac_url);
        assert_non_empty("settings.proxy_pac_hint", s.settings.proxy_pac_hint);
        assert_non_empty("settings.proxy_pac_invalid", s.settings.proxy_pac_invalid);
        assert_non_empty("settings.user_agent", s.settings.user_agent);
        assert_non_empty(
            "settings.user_agent_placeholder",
            s.settings.user_agent_placeholder,
        );
        assert_non_empty("settings.ignore_ssl", s.settings.ignore_ssl);
        assert_non_empty(
            "settings.browser_enable_bridge",
            s.settings.browser_enable_bridge,
        );
        assert_non_empty(
            "settings.browser_status_stopped",
            s.settings.browser_status_stopped,
        );
        assert_non_empty("settings.browser_http_port", s.settings.browser_http_port);
        assert_non_empty(
            "settings.browser_local_only_hint",
            s.settings.browser_local_only_hint,
        );
        assert_non_empty(
            "settings.browser_extension_heading",
            s.settings.browser_extension_heading,
        );
        assert_non_empty(
            "settings.browser_extension_hint",
            s.settings.browser_extension_hint,
        );
        assert_non_empty(
            "settings.browser_install_chrome_extension",
            s.settings.browser_install_chrome_extension,
        );
        assert_non_empty(
            "settings.browser_install_edge_extension",
            s.settings.browser_install_edge_extension,
        );
        assert_non_empty(
            "settings.browser_open_extension_store",
            s.settings.browser_open_extension_store,
        );
        assert_non_empty(
            "settings.browser_remove_extension_registration",
            s.settings.browser_remove_extension_registration,
        );
        assert_non_empty(
            "settings.browser_remove_extension_registration_hint",
            s.settings.browser_remove_extension_registration_hint,
        );
        assert_non_empty(
            "settings.browser_extension_removed_ok",
            s.settings.browser_extension_removed_ok,
        );
        assert_non_empty(
            "settings.browser_extension_store_opened",
            s.settings.browser_extension_store_opened,
        );
        assert_non_empty(
            "settings.browser_extra_ext_id",
            s.settings.browser_extra_ext_id,
        );
        assert_non_empty(
            "settings.browser_native_heading",
            s.settings.browser_native_heading,
        );
        assert_non_empty(
            "settings.browser_native_hint",
            s.settings.browser_native_hint,
        );
        assert_non_empty(
            "settings.browser_install_chrome",
            s.settings.browser_install_chrome,
        );
        assert_non_empty(
            "settings.browser_install_edge",
            s.settings.browser_install_edge,
        );
        assert_non_empty(
            "settings.browser_install_all",
            s.settings.browser_install_all,
        );
        assert_non_empty(
            "settings.browser_uninstall_all",
            s.settings.browser_uninstall_all,
        );
        assert_non_empty(
            "settings.browser_uninstalled_ok",
            s.settings.browser_uninstalled_ok,
        );
        assert_non_empty("settings.windows_heading", s.settings.windows_heading);
        assert_non_empty("settings.windows_autostart", s.settings.windows_autostart);
        assert_non_empty(
            "settings.windows_autostart_hint",
            s.settings.windows_autostart_hint,
        );
        assert_non_empty("settings.windows_deeplink", s.settings.windows_deeplink);
        assert_non_empty(
            "settings.windows_deeplink_registered",
            s.settings.windows_deeplink_registered,
        );
        assert_non_empty(
            "settings.windows_deeplink_unregistered",
            s.settings.windows_deeplink_unregistered,
        );
        assert_non_empty(
            "settings.windows_deeplink_installed",
            s.settings.windows_deeplink_installed,
        );
        assert_non_empty(
            "settings.windows_deeplink_removed",
            s.settings.windows_deeplink_removed,
        );
        assert_non_empty("settings.tab_about", s.settings.tab_about);

        // Queue, Category, DeleteConfirm, Toast
        assert_non_empty("queue.title", s.queue.title);
        assert_non_empty("queue.new_queue", s.queue.new_queue);
        assert_non_empty("queue.create", s.queue.create);
        assert_non_empty("queue.default_name", s.queue.default_name);
        assert_non_empty("queue.name", s.queue.name);
        assert_non_empty("queue.max_concurrent", s.queue.max_concurrent);
        assert_non_empty("queue.stop_on_empty", s.queue.stop_on_empty);
        assert_non_empty("queue.schedule_heading", s.queue.schedule_heading);
        assert_non_empty("queue.auto_start", s.queue.auto_start);
        assert_non_empty("queue.auto_stop", s.queue.auto_stop);
        assert_non_empty("queue.days_label", s.queue.days_label);
        assert_non_empty("queue.start", s.queue.start);
        assert_non_empty("queue.stop", s.queue.stop);
        assert_non_empty("queue.err_name_empty", s.queue.err_name_empty);
        assert_non_empty("queue.err_time_invalid", s.queue.err_time_invalid);
        assert_non_empty("queue.err_days_empty", s.queue.err_days_empty);
        assert_non_empty(
            "queue.err_cannot_delete_main",
            s.queue.err_cannot_delete_main,
        );
        assert_non_empty("queue.tab_settings", s.queue.tab_settings);
        assert_non_empty("queue.tab_items", s.queue.tab_items);
        assert_non_empty("queue.items_empty", s.queue.items_empty);
        assert_non_empty("queue.move_up", s.queue.move_up);
        assert_non_empty("queue.move_down", s.queue.move_down);
        assert_non_empty("queue.remove_item", s.queue.remove_item);

        assert_non_empty("category.title_new", s.category.title_new);
        assert_non_empty("category.title_edit", s.category.title_edit);
        assert_non_empty("category.name", s.category.name);
        assert_non_empty("category.extensions", s.category.extensions);
        assert_non_empty("category.folder", s.category.folder);
        assert_non_empty("category.err_name_empty", s.category.err_name_empty);

        assert_non_empty("delete_confirm.title", s.delete_confirm.title);
        assert_non_empty(
            "delete_confirm.also_delete_file",
            s.delete_confirm.also_delete_file,
        );
        assert_non_empty("delete_confirm.cancel", s.delete_confirm.cancel);
        assert_non_empty("delete_confirm.delete", s.delete_confirm.delete);
        assert_non_empty("delete_confirm.reset_title", s.delete_confirm.reset_title);
        assert_non_empty("delete_confirm.reset_action", s.delete_confirm.reset_action);
        assert_non_empty("delete_confirm.reset_impact", s.delete_confirm.reset_impact);
        assert_non_empty(
            "delete_confirm.delete_queue_title",
            s.delete_confirm.delete_queue_title,
        );
        assert_non_empty(
            "delete_confirm.delete_category_title",
            s.delete_confirm.delete_category_title,
        );

        assert_non_empty("update.section_title", s.update.section_title);
        assert_non_empty("update.check", s.update.check);
        assert_non_empty("update.checking", s.update.checking);
        assert_non_empty("update.status_idle", s.update.status_idle);
        assert_non_empty("update.up_to_date", s.update.up_to_date);
        assert_non_empty("update.startup_check", s.update.startup_check);
        assert_non_empty("update.startup_check_hint", s.update.startup_check_hint);
        assert_non_empty("update.check_interval", s.update.check_interval);
        assert_non_empty("update.check_interval_hint", s.update.check_interval_hint);
        assert_non_empty("update.auto_download", s.update.auto_download);
        assert_non_empty("update.auto_download_hint", s.update.auto_download_hint);
        assert_non_empty("update.download_throttle", s.update.download_throttle);
        assert_non_empty(
            "update.download_throttle_hint",
            s.update.download_throttle_hint,
        );
        assert_non_empty("update.auto_restart", s.update.auto_restart);
        assert_non_empty("update.auto_restart_hint", s.update.auto_restart_hint);
        assert_non_empty("update.download", s.update.download);
        assert_non_empty("update.install_restart", s.update.install_restart);
        assert_non_empty("update.open_release", s.update.open_release);
        assert_non_empty("update.retry", s.update.retry);
        assert_non_empty("update.later", s.update.later);
        assert_non_empty("about.tagline", s.about.tagline);
        assert_non_empty("about.version_label", s.about.version_label);
        assert_non_empty("about.section_feedback", s.about.section_feedback);
        assert_non_empty("about.feedback_hint", s.about.feedback_hint);
        assert_non_empty("about.report_issue", s.about.report_issue);
        assert_non_empty("about.open_logs", s.about.open_logs);
        assert_non_empty("about.log_folder_label", s.about.log_folder_label);
        assert_non_empty("about.section_project", s.about.section_project);
        assert_non_empty("about.repository", s.about.repository);
        assert_non_empty("about.open_repository", s.about.open_repository);
        assert_non_empty("about.author", s.about.author);
        assert_non_empty("about.upstream", s.about.upstream);
        assert_non_empty("about.license", s.about.license);
        assert_non_empty("about.close", s.about.close);
        assert_non_empty("toast.settings_saved", s.toast.settings_saved);
        assert_non_empty("toast.settings_applied", s.toast.settings_applied);
        assert_non_empty("toast.link_copied", s.toast.link_copied);
        assert_non_empty("toast.checksum_copied", s.toast.checksum_copied);
        assert_non_empty("toast.checksum_saved", s.toast.checksum_saved);
        assert_non_empty("toast.checksum_cleared", s.toast.checksum_cleared);
        assert_non_empty("toast.queue_started", s.toast.queue_started);
        assert_non_empty("toast.queue_stopped", s.toast.queue_stopped);
        assert_non_empty("toast.download_reset", s.toast.download_reset);

        // Tray
        assert_non_empty("tray.tooltip", s.tray.tooltip);
        assert_non_empty("tray.show_window", s.tray.show_window);
        assert_non_empty("tray.add_from_clipboard", s.tray.add_from_clipboard);
        assert_non_empty("tray.pause_all", s.tray.pause_all);
        assert_non_empty("tray.resume_all", s.tray.resume_all);
        assert_non_empty("tray.speed_limit", s.tray.speed_limit);
        assert_non_empty("tray.settings", s.tray.settings);
        assert_non_empty("tray.exit", s.tray.exit);
        assert_non_empty("tray.balloon_title", s.tray.balloon_title);
        assert_non_empty("tray.balloon_body", s.tray.balloon_body);
        assert_non_empty("tray.notify_completed_title", s.tray.notify_completed_title);
        assert_non_empty("tray.notify_error_title", s.tray.notify_error_title);

        // Power
        assert_non_empty("power.after_completion", s.power.after_completion);
        assert_non_empty("power.action_none", s.power.action_none);
        assert_non_empty("power.action_shutdown", s.power.action_shutdown);
        assert_non_empty("power.action_sleep", s.power.action_sleep);
        assert_non_empty("power.action_hibernate", s.power.action_hibernate);
        assert_non_empty("power.status_chip_prefix", s.power.status_chip_prefix);
        assert_non_empty("power.status_chip_tooltip", s.power.status_chip_tooltip);
        assert_non_empty("power.progress_label", s.power.progress_label);
        assert_non_empty("power.progress_hint", s.power.progress_hint);
        assert_non_empty("power.countdown_title", s.power.countdown_title);
        assert_non_empty("power.cancel", s.power.cancel);
        assert_non_empty("power.execute_now", s.power.execute_now);
        assert_non_empty("power.wait_for_all", s.power.wait_for_all);
        assert_non_empty("power.cancelled_toast", s.power.cancelled_toast);
        assert_non_empty("power.trigger_all_downloads", s.power.trigger_all_downloads);

        // Checksum dialog & related strings
        assert_non_empty("edit_dialog.checksum", s.edit_dialog.checksum);
        assert_non_empty(
            "edit_dialog.checksum_placeholder",
            s.edit_dialog.checksum_placeholder,
        );
        assert_non_empty(
            "edit_dialog.err_checksum_invalid",
            s.edit_dialog.err_checksum_invalid,
        );
        assert_non_empty("progress.verify_checksum", s.progress.verify_checksum);
        assert_non_empty("checksum.title", s.checksum.title);
        assert_non_empty("checksum.algorithm", s.checksum.algorithm);
        assert_non_empty("checksum.algorithm_auto", s.checksum.algorithm_auto);
        assert_non_empty("checksum.check_all", s.checksum.check_all);
        assert_non_empty("checksum.recheck", s.checksum.recheck);
        assert_non_empty("checksum.cancel_check", s.checksum.cancel_check);
        assert_non_empty("checksum.close", s.checksum.close);
        assert_non_empty("checksum.expected_label", s.checksum.expected_label);
        assert_non_empty(
            "checksum.expected_placeholder",
            s.checksum.expected_placeholder,
        );
        assert_non_empty("checksum.computed_label", s.checksum.computed_label);
        assert_non_empty("checksum.save", s.checksum.save);
        assert_non_empty("checksum.save_tooltip", s.checksum.save_tooltip);
        assert_non_empty("checksum.copy", s.checksum.copy);
        assert_non_empty("checksum.copy_tooltip", s.checksum.copy_tooltip);
        assert_non_empty("checksum.status_idle", s.checksum.status_idle);
        assert_non_empty("checksum.status_checking", s.checksum.status_checking);
        assert_non_empty("checksum.status_matches", s.checksum.status_matches);
        assert_non_empty(
            "checksum.status_does_not_match",
            s.checksum.status_does_not_match,
        );
        assert_non_empty(
            "checksum.status_algorithm_mismatch",
            s.checksum.status_algorithm_mismatch,
        );
        assert_non_empty("checksum.status_computed", s.checksum.status_computed);
        assert_non_empty(
            "checksum.status_missing_file",
            s.checksum.status_missing_file,
        );
        assert_non_empty("checksum.status_error", s.checksum.status_error);
        assert_non_empty(
            "checksum.err_invalid_expected",
            s.checksum.err_invalid_expected,
        );
        assert_non_empty(
            "checksum.missing_file_detail",
            s.checksum.missing_file_detail,
        );
        assert_non_empty(
            "checksum.no_completed_selected",
            s.checksum.no_completed_selected,
        );
        assert_non_empty("checksum.no_expected_hint", s.checksum.no_expected_hint);

        // Per-host rules & related additions
        assert_non_empty("toolbar.host_rules", s.toolbar.host_rules);
        assert_non_empty(
            "settings.section_per_host_rules",
            s.settings.section_per_host_rules,
        );
        assert_non_empty(
            "settings.per_host_rules_hint",
            s.settings.per_host_rules_hint,
        );
        assert_non_empty(
            "settings.manage_per_host_rules",
            s.settings.manage_per_host_rules,
        );
        assert_non_empty("edit_dialog.threads", s.edit_dialog.threads);
        assert_non_empty(
            "edit_dialog.threads_placeholder",
            s.edit_dialog.threads_placeholder,
        );
        assert_non_empty(
            "edit_dialog.speed_limit_kbps",
            s.edit_dialog.speed_limit_kbps,
        );
        assert_non_empty(
            "edit_dialog.speed_limit_hint",
            s.edit_dialog.speed_limit_hint,
        );
        assert_non_empty(
            "edit_dialog.save_as_host_rule",
            s.edit_dialog.save_as_host_rule,
        );
        assert_non_empty(
            "edit_dialog.err_threads_invalid",
            s.edit_dialog.err_threads_invalid,
        );
        assert_non_empty("per_host_rules.title", s.per_host_rules.title);
        assert_non_empty(
            "per_host_rules.rules_heading",
            s.per_host_rules.rules_heading,
        );
        assert_non_empty("per_host_rules.new_rule", s.per_host_rules.new_rule);
        assert_non_empty("per_host_rules.empty_list", s.per_host_rules.empty_list);
        assert_non_empty("per_host_rules.editor_new", s.per_host_rules.editor_new);
        assert_non_empty("per_host_rules.editor_edit", s.per_host_rules.editor_edit);
        assert_non_empty("per_host_rules.host", s.per_host_rules.host);
        assert_non_empty(
            "per_host_rules.host_placeholder",
            s.per_host_rules.host_placeholder,
        );
        assert_non_empty("per_host_rules.host_hint", s.per_host_rules.host_hint);
        assert_non_empty("per_host_rules.username", s.per_host_rules.username);
        assert_non_empty(
            "per_host_rules.username_placeholder",
            s.per_host_rules.username_placeholder,
        );
        assert_non_empty("per_host_rules.password", s.per_host_rules.password);
        assert_non_empty(
            "per_host_rules.password_placeholder",
            s.per_host_rules.password_placeholder,
        );
        assert_non_empty(
            "per_host_rules.show_password",
            s.per_host_rules.show_password,
        );
        assert_non_empty(
            "per_host_rules.hide_password",
            s.per_host_rules.hide_password,
        );
        assert_non_empty("per_host_rules.user_agent", s.per_host_rules.user_agent);
        assert_non_empty(
            "per_host_rules.user_agent_placeholder",
            s.per_host_rules.user_agent_placeholder,
        );
        assert_non_empty("per_host_rules.threads", s.per_host_rules.threads);
        assert_non_empty(
            "per_host_rules.threads_placeholder",
            s.per_host_rules.threads_placeholder,
        );
        assert_non_empty(
            "per_host_rules.speed_limit_kbps",
            s.per_host_rules.speed_limit_kbps,
        );
        assert_non_empty(
            "per_host_rules.speed_limit_placeholder",
            s.per_host_rules.speed_limit_placeholder,
        );
        assert_non_empty(
            "per_host_rules.blank_inherit_hint",
            s.per_host_rules.blank_inherit_hint,
        );
        assert_non_empty("per_host_rules.apply_rule", s.per_host_rules.apply_rule);
        assert_non_empty("per_host_rules.add_rule", s.per_host_rules.add_rule);
        assert_non_empty("per_host_rules.delete_rule", s.per_host_rules.delete_rule);
        assert_non_empty("per_host_rules.save", s.per_host_rules.save);
        assert_non_empty("per_host_rules.cancel", s.per_host_rules.cancel);
        assert_non_empty("per_host_rules.badge_auth", s.per_host_rules.badge_auth);
        assert_non_empty("per_host_rules.badge_ua", s.per_host_rules.badge_ua);
        assert_non_empty(
            "per_host_rules.badge_no_overrides",
            s.per_host_rules.badge_no_overrides,
        );
        assert_non_empty("per_host_rules.saved_toast", s.per_host_rules.saved_toast);
        assert_non_empty(
            "per_host_rules.err_host_empty",
            s.per_host_rules.err_host_empty,
        );
        assert_non_empty(
            "per_host_rules.err_host_duplicate",
            s.per_host_rules.err_host_duplicate,
        );
        assert_non_empty(
            "per_host_rules.err_threads_invalid",
            s.per_host_rules.err_threads_invalid,
        );
        assert_non_empty(
            "per_host_rules.err_speed_limit_invalid",
            s.per_host_rules.err_speed_limit_invalid,
        );
    }

    #[test]
    fn language_pref_round_trip() {
        assert_eq!(LanguagePref::System.id(), "system");
        assert_eq!(LanguagePref::En.id(), "en");
        assert_eq!(LanguagePref::ZhCn.id(), "zh-CN");

        assert_eq!(LanguagePref::from_option(None), LanguagePref::System);
        assert_eq!(LanguagePref::from_option(Some("")), LanguagePref::System);
        assert_eq!(
            LanguagePref::from_option(Some("system")),
            LanguagePref::System
        );
        assert_eq!(LanguagePref::from_option(Some("en")), LanguagePref::En);
        assert_eq!(LanguagePref::from_option(Some("en-US")), LanguagePref::En);
        assert_eq!(LanguagePref::from_option(Some("zh-CN")), LanguagePref::ZhCn);
        assert_eq!(
            LanguagePref::from_option(Some("zh_Hans")),
            LanguagePref::ZhCn
        );
        assert_eq!(LanguagePref::from_option(Some("zh-SG")), LanguagePref::ZhCn);
        assert_eq!(
            LanguagePref::from_option(Some("fr-FR")),
            LanguagePref::System
        );

        assert_eq!(LanguagePref::System.to_option(), None);
        assert_eq!(LanguagePref::En.to_option().as_deref(), Some("en"));
        assert_eq!(LanguagePref::ZhCn.to_option().as_deref(), Some("zh-CN"));
    }

    #[test]
    fn language_pref_resolve_system_locales() {
        assert_eq!(LanguagePref::En.resolve(Some("zh-CN")), Locale::En);
        assert_eq!(LanguagePref::ZhCn.resolve(Some("en-US")), Locale::ZhCn);

        assert_eq!(LanguagePref::System.resolve(Some("zh-CN")), Locale::ZhCn);
        assert_eq!(LanguagePref::System.resolve(Some("zh_Hans")), Locale::ZhCn);
        assert_eq!(LanguagePref::System.resolve(Some("zh-SG")), Locale::ZhCn);
        assert_eq!(
            LanguagePref::System.resolve(Some("zh-Hans-CN")),
            Locale::ZhCn
        );
        assert_eq!(LanguagePref::System.resolve(Some("en-US")), Locale::En);
        assert_eq!(LanguagePref::System.resolve(Some("ja-JP")), Locale::En);
        assert_eq!(LanguagePref::System.resolve(None), Locale::En);
        assert_eq!(LanguagePref::System.resolve(Some("")), Locale::En);
    }

    #[test]
    fn all_catalogs_non_empty() {
        for loc in Locale::ALL {
            verify_catalog_populated(get(loc));
        }
    }

    #[test]
    fn format_helpers_non_empty_in_all_locales() {
        for loc in Locale::ALL {
            let s = get(loc);
            assert!(s.fmt_bridge_pill_online(15151).contains("15151"));
            assert_non_empty("fmt_bridge_pill_offline", &s.fmt_bridge_pill_offline());
            assert!(s.fmt_bridge_listening(15151).contains("15151"));
            assert!(s.fmt_sidebar_count("All", 7).contains('7'));
            assert!(s.fmt_shortcut_hint("Add", "Ctrl+N").contains("Ctrl+N"));
            assert!(s.fmt_table_header_count("All", 5, 5).contains('5'));
            assert!(s.fmt_table_header_count("All", 2, 5).contains("2"));
            assert!(s.fmt_status_bar_label("Active").contains("Active"));
            assert!(s.fmt_speed_limit_badge(Some("512 KB")).contains("512 KB"));
            assert_non_empty(
                "fmt_speed_limit_badge(None)",
                &s.fmt_speed_limit_badge(None),
            );
            assert!(s.fmt_probe_result("12 MB", true).contains("12 MB"));
            assert!(s.fmt_probe_result("12 MB", false).contains("12 MB"));
            assert!(s.fmt_probe_failed("timeout").contains("timeout"));
            assert!(s.fmt_ext_prefill_note(21, true).contains("21"));
            assert!(s.fmt_ext_prefill_note(1, false).contains('1'));
            assert!(!s.fmt_ext_prefill_note(0, true).is_empty());
            assert!(s.fmt_ext_prefill_note(0, false).is_empty());
            assert!(s.fmt_current_version("0.1.0").contains("0.1.0"));
            assert!(s.fmt_about_open_failed("denied").contains("denied"));
            assert!(s.fmt_update_available("0.2.0").contains("0.2.0"));
            assert!(s
                .fmt_update_available_with_size("0.2.0", "12 MB")
                .contains("12 MB"));
            assert!(s.fmt_update_downloading(45).contains("45%"));
            assert!(s.fmt_update_ready("0.2.0").contains("0.2.0"));
            assert!(s.fmt_update_failed("timeout").contains("timeout"));
            assert!(s.fmt_progress_window_title(42, "a.zip").contains("42%"));
            assert!(s.fmt_completed_window_title("a.zip").contains("a.zip"));
            assert!(s.fmt_speed_with_avg("2 MB/s", "1 MB/s").contains("2 MB/s"));
            assert!(s.fmt_segments_count(8).contains('8'));
            assert!(s.fmt_status_preparing_pct(35).contains("35%"));
            assert!(s.fmt_status_retrying(2.5).contains("2.5"));
            assert!(s.fmt_status_error("404").contains("404"));
            assert!(s.fmt_delete_prompt("file.bin").contains("file.bin"));
            assert!(s.fmt_delete_prompt_count(3).contains('3'));
            assert!(s
                .fmt_browser_extension_submitted("Chrome")
                .contains("Chrome"));
            assert!(s
                .fmt_browser_extension_failed("access denied")
                .contains("access denied"));
            assert!(s
                .fmt_browser_extension_status("Edge", true)
                .contains("Edge"));
            assert!(s
                .fmt_browser_extension_status("Edge", false)
                .contains("Edge"));
            assert!(s.fmt_native_host_installed("Chrome").contains("Chrome"));
            assert!(s
                .fmt_native_host_failed("access denied")
                .contains("access denied"));
            assert!(s.fmt_native_host_status("Edge", true).contains("Edge"));
            assert!(s.fmt_native_host_status("Edge", false).contains("Edge"));
            assert_non_empty("fmt_browser_all_target", s.fmt_browser_all_target());
            assert!(s.fmt_invalid_proxy_config("bad").contains("bad"));
            assert!(s.fmt_autostart_failed("denied").contains("denied"));
            assert!(s
                .fmt_settings_save_failed("disk full")
                .contains("disk full"));
            assert!(s.fmt_bridge_start_failed("in use").contains("in use"));
            assert!(s.fmt_moved_to_queue("Main").contains("Main"));
            assert!(s.fmt_moved_to_queue_count(3, "Main").contains("Main"));
            assert!(s.fmt_removed_item("a.zip").contains("a.zip"));
            assert!(s.fmt_removed_items(3).contains('3'));
            assert!(s.fmt_started_item("a.zip").contains("a.zip"));
            assert!(s.fmt_waiting_item("a.zip").contains("a.zip"));
            assert!(s.fmt_queued_item("a.zip").contains("a.zip"));
            assert!(s.fmt_added_item("a.zip").contains("a.zip"));
            assert!(s.fmt_add_failed("disk full").contains("disk full"));
            assert!(s.fmt_edit_window_title("a.zip").contains("a.zip"));
            assert!(s.fmt_edit_captured_note(3, true).contains('3'));
            assert!(s.fmt_edit_captured_note(2, false).contains('2'));
            assert_non_empty(
                "fmt_edit_captured_note(0, true)",
                &s.fmt_edit_captured_note(0, true),
            );
            assert_non_empty(
                "fmt_edit_captured_note(0, false)",
                &s.fmt_edit_captured_note(0, false),
            );
            assert!(s.fmt_edit_saved("a.zip").contains("a.zip"));
            assert!(s.fmt_edit_saved_and_resumed("a.zip").contains("a.zip"));
            assert!(s.fmt_edit_saved_and_waiting("a.zip").contains("a.zip"));
            assert!(s.fmt_edit_save_failed("io").contains("io"));
            assert!(s.fmt_edit_load_failed("missing").contains("missing"));
            assert!(s.fmt_added_from_browser(42).contains("#42"));
            assert_non_empty("fmt_removed_from_queue", &s.fmt_removed_from_queue());
            assert!(s.fmt_removed_from_queue_count(3).contains('3'));
            let move_err = s.fmt_move_to_queue_failed("Main", "not found");
            assert!(move_err.contains("Main") && move_err.contains("not found"));
            assert!(s.fmt_remove_from_queue_failed("locked").contains("locked"));
            assert!(s.fmt_reset_failed("io error").contains("io error"));
            assert_non_empty("fmt_batch_tab_label(0)", &s.fmt_batch_tab_label(0));
            assert!(s.fmt_batch_tab_label(5).contains('5'));
            assert!(s.fmt_batch_selected_count(3, 5).contains('3'));
            assert!(s.fmt_import_summary(4, 2).contains('4'));
            assert!(s.fmt_import_summary(4, 2).contains('2'));
            assert!(s.fmt_import_summary(4, 0).contains('4'));
            assert!(s.fmt_import_read_failed("denied").contains("denied"));
            assert!(s.fmt_wildcard_preview_count(50).contains("50"));
            assert!(s.fmt_wildcard_limit_exceeded(1001, 1000).contains("1001"));
            assert!(s.fmt_wildcard_limit_exceeded(1001, 1000).contains("1000"));
            assert!(s.fmt_batch_item_attachments(2, true, true).contains('2'));
            assert!(s
                .fmt_batch_add_summary(BatchAddKind::StartNow, 5, 0, 0, 0)
                .contains('5'));
            assert!(s
                .fmt_batch_add_summary(BatchAddKind::StartNow, 5, 2, 1, 1)
                .contains('2'));
            assert!(s
                .fmt_batch_add_summary(BatchAddKind::AddToQueue, 3, 0, 0, 0)
                .contains('3'));
            assert!(s
                .fmt_batch_add_summary(BatchAddKind::DownloadLater, 3, 0, 0, 2)
                .contains('2'));
            assert!(s
                .fmt_batch_start_all_failed(2, 0, "network down")
                .contains("network down"));
            assert!(s
                .fmt_batch_start_all_failed(2, 1, "network down")
                .contains('1'));
            assert!(s.fmt_queue_scheduled_started("Night").contains("Night"));
            assert!(s.fmt_queue_scheduled_stopped("Night").contains("Night"));
            assert!(s.fmt_queue_completed_empty("Night").contains("Night"));
            assert!(s.fmt_reset_prompt("iso.bin").contains("iso.bin"));
            assert!(s.fmt_delete_queue_prompt("Night").contains("Night"));
            assert!(s.fmt_delete_queue_impact(3, true).contains('3'));
            assert_non_empty(
                "fmt_delete_queue_impact(0, true)",
                &s.fmt_delete_queue_impact(0, true),
            );
            assert!(s.fmt_delete_queue_impact(2, false).contains('2'));
            assert_non_empty(
                "fmt_delete_queue_impact(0, false)",
                &s.fmt_delete_queue_impact(0, false),
            );
            assert!(s.fmt_delete_category_prompt("Video").contains("Video"));
            assert!(s.fmt_delete_category_impact(4).contains('4'));
            assert_non_empty(
                "fmt_delete_category_impact(0)",
                &s.fmt_delete_category_impact(0),
            );
            assert!(s.fmt_batch_cleared(5).contains('5'));
            assert!(s.fmt_batch_row_removed("a.zip").contains("a.zip"));
            assert!(s.fmt_batch_collision_tooltip("a.zip").contains("a.zip"));
            for strategy in [
                abdm_core::OnDuplicateStrategy::AddNumber,
                abdm_core::OnDuplicateStrategy::Override,
                abdm_core::OnDuplicateStrategy::Abort,
            ] {
                assert!(s.fmt_batch_collision_banner(2, strategy).contains('2'));
            }
            assert!(s
                .fmt_checksum_algorithm_mismatch_detail("MD5", "SHA-256")
                .contains("MD5"));
            assert!(s
                .fmt_checksum_algorithm_mismatch_detail("MD5", "SHA-256")
                .contains("SHA-256"));
            assert!(s.fmt_checksum_recheck_with("MD5").contains("MD5"));
            for action in abdm_core::PowerAction::ALL {
                assert_non_empty("power_action_label", s.power_action_label(action));
                assert_non_empty("fmt_power_status_chip", &s.fmt_power_status_chip(action));
            }
            assert!(s
                .fmt_power_countdown_heading(abdm_core::PowerAction::Shutdown, 30)
                .contains("30"));
            assert!(s
                .fmt_power_trigger_queue_completed("Overnight")
                .contains("Overnight"));
            assert!(s
                .fmt_power_trigger_queue_end_time("Overnight")
                .contains("Overnight"));
            assert!(s
                .fmt_power_trigger_download_completed("ubuntu.iso")
                .contains("ubuntu.iso"));
            assert!(s.fmt_power_active_downloads_warning(1).contains('1'));
            assert!(s.fmt_power_active_downloads_warning(3).contains('3'));
            assert_non_empty(
                "fmt_power_deferred_toast",
                &s.fmt_power_deferred_toast(abdm_core::PowerAction::Sleep),
            );
            assert!(s
                .fmt_power_action_failed(abdm_core::PowerAction::Hibernate, "disabled")
                .contains("disabled"));
            assert!(s
                .fmt_power_tray_notification(abdm_core::PowerAction::Shutdown, 30)
                .contains("30"));
            assert!(s.fmt_host_rule_threads(4).contains('4'));
            assert!(s.fmt_host_rule_speed_kbps(512).contains("512"));
            assert!(s
                .fmt_host_rule_matched_banner("*.example.com", "Auth")
                .contains("*.example.com"));
            assert!(s.fmt_host_rules_save_failed("io").contains("io"));
        }
    }

    #[test]
    fn async_toast_formatters_are_localized_in_en_and_zh_cn() {
        let en = get(Locale::En);
        let zh = get(Locale::ZhCn);

        assert_eq!(
            en.fmt_added_from_browser(7),
            "Added download #7 from browser."
        );
        assert_eq!(zh.fmt_added_from_browser(7), "已从浏览器添加下载 #7。");

        assert_eq!(en.fmt_removed_from_queue(), "Removed from queue.");
        assert_eq!(zh.fmt_removed_from_queue(), "已从队列移除。");

        assert_eq!(
            en.fmt_removed_from_queue_count(2),
            "Removed 2 items from queue."
        );
        assert_eq!(
            zh.fmt_removed_from_queue_count(2),
            "已从队列移除 2 个项目。"
        );

        assert_eq!(
            en.fmt_move_to_queue_failed("Main", "boom"),
            "Could not move to queue \"Main\": boom."
        );
        assert_eq!(
            zh.fmt_move_to_queue_failed("Main", "boom"),
            "移至队列“Main”失败：boom。"
        );

        assert_eq!(
            en.fmt_remove_from_queue_failed("boom"),
            "Could not remove from queue: boom."
        );
        assert_eq!(
            zh.fmt_remove_from_queue_failed("boom"),
            "从队列移除失败：boom。"
        );

        assert_eq!(
            en.fmt_reset_failed("boom"),
            "Could not reset download: boom."
        );
        assert_eq!(zh.fmt_reset_failed("boom"), "重置下载失败：boom。");

        assert_eq!(
            en.fmt_waiting_item("a.zip"),
            "Added \"a.zip\" (waiting for an available slot)."
        );
        assert_eq!(
            zh.fmt_waiting_item("a.zip"),
            "已添加“a.zip”（等待空闲下载槽位）。"
        );

        assert_eq!(
            en.fmt_edit_saved_and_waiting("a.zip"),
            "Updated link for \"a.zip\" (waiting for an available slot)."
        );
        assert_eq!(
            zh.fmt_edit_saved_and_waiting("a.zip"),
            "已更新“a.zip”的链接（等待空闲下载槽位）。"
        );

        assert_eq!(
            en.fmt_batch_add_summary(BatchAddKind::StartNow, 3, 0, 0, 0),
            "Started 3 download(s)."
        );
        assert_eq!(
            zh.fmt_batch_add_summary(BatchAddKind::StartNow, 3, 0, 0, 0),
            "已开始 3 个下载任务。"
        );
        assert_eq!(
            en.fmt_batch_add_summary(BatchAddKind::StartNow, 4, 1, 1, 2),
            "Started 2 download(s); 1 waiting; 1 failed to start; 2 failed to add."
        );
        assert_eq!(
            zh.fmt_batch_add_summary(BatchAddKind::StartNow, 4, 1, 1, 2),
            "已开始 2 个下载任务，1 个等待中，1 个启动失败，2 个添加失败。"
        );
        assert_eq!(
            en.fmt_batch_add_summary(BatchAddKind::StartNow, 2, 2, 0, 0),
            "2 download(s) waiting."
        );
        assert_eq!(
            zh.fmt_batch_add_summary(BatchAddKind::StartNow, 2, 2, 0, 0),
            "2 个下载任务等待中。"
        );
        assert_eq!(
            en.fmt_batch_start_all_failed(2, 0, "denied"),
            "Added 2 download(s), but none could start: denied."
        );
        assert_eq!(
            zh.fmt_batch_start_all_failed(2, 0, "denied"),
            "已添加 2 个下载任务，但均未能启动：denied。"
        );
        assert_eq!(
            en.fmt_batch_start_all_failed(2, 1, "denied"),
            "Added 2 download(s), but none could start (1 failed to add): denied."
        );
        assert_eq!(
            zh.fmt_batch_start_all_failed(2, 1, "denied"),
            "已添加 2 个下载任务，但均未能启动（1 个添加失败）：denied。"
        );
    }
}
