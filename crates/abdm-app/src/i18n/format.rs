use super::{Locale, Strings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchAddKind {
    StartNow,
    AddToQueue,
    DownloadLater,
}

/// Dynamic message formatters so callers avoid manual string concatenation.
impl Strings {
    pub fn fmt_bridge_pill_online(&self, port: u16) -> String {
        match self.locale {
            Locale::En => format!("Listening :{port}"),
            Locale::ZhCn => format!("本地监听 :{port}"),
        }
    }

    pub fn fmt_bridge_pill_offline(&self) -> String {
        self.toolbar.bridge_off.to_string()
    }

    pub fn fmt_bridge_listening(&self, port: u16) -> String {
        match self.locale {
            Locale::En => format!("Listening on 127.0.0.1:{port} (local loopback)"),
            Locale::ZhCn => format!("正在监听 127.0.0.1:{port}（仅本机回环）"),
        }
    }

    pub fn fmt_sidebar_count(&self, label: &str, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{label} ({count})"),
            Locale::ZhCn => format!("{label}（{count}）"),
        }
    }

    /// Sidebar queue label with a plain-text running indicator and item count.
    pub fn fmt_sidebar_queue(&self, name: &str, running: bool, count: usize) -> String {
        let label = if running {
            match self.locale {
                Locale::En => format!("{name}, {}", self.sidebar.running),
                Locale::ZhCn => format!("{name}，{}", self.sidebar.running),
            }
        } else {
            name.to_string()
        };
        self.fmt_sidebar_count(&label, count)
    }

    /// Table header label with a plain-text sort-order suffix.
    pub fn fmt_table_sort_header(&self, title: &str, order: &str) -> String {
        match self.locale {
            Locale::En => format!("{title} ({order})"),
            Locale::ZhCn => format!("{title}（{order}）"),
        }
    }

    /// Formats an action label with its keyboard shortcut hint, e.g. `Add URL (Ctrl+N)`.
    pub fn fmt_shortcut_hint(&self, action: &str, keys: &str) -> String {
        match self.locale {
            Locale::En => format!("{action} ({keys})"),
            Locale::ZhCn => format!("{action}（{keys}）"),
        }
    }

    pub fn fmt_table_header_count(&self, view_title: &str, shown: usize, total: usize) -> String {
        if shown == total {
            match self.locale {
                Locale::En => format!("{view_title} ({total})"),
                Locale::ZhCn => format!("{view_title}（{total}）"),
            }
        } else {
            match self.locale {
                Locale::En => format!("{view_title} ({shown} of {total})"),
                Locale::ZhCn => format!("{view_title}（{shown}/{total}）"),
            }
        }
    }

    /// Label part of a status-bar key/value pair, so the value can be rendered with tabular digits.
    pub fn fmt_status_bar_label(&self, label: &str) -> String {
        match self.locale {
            Locale::En => format!("{label}:"),
            Locale::ZhCn => format!("{label}："),
        }
    }

    pub fn fmt_speed_limit_badge(&self, limit_per_sec: Option<&str>) -> String {
        match limit_per_sec {
            Some(rate) => match self.locale {
                Locale::En => format!("{}: {rate}/s", self.status_bar.limit),
                Locale::ZhCn => format!("{}：{rate}/s", self.status_bar.limit),
            },
            None => match self.locale {
                Locale::En => format!("{}: {}", self.status_bar.limit, self.status_bar.unlimited),
                Locale::ZhCn => format!("{}：{}", self.status_bar.limit, self.status_bar.unlimited),
            },
        }
    }

    pub fn fmt_probe_result(&self, size: &str, resume_supported: bool) -> String {
        let resume = if resume_supported {
            self.common.yes
        } else {
            self.common.no
        };
        match self.locale {
            Locale::En => format!("Size: {size} | Resume: {resume}"),
            Locale::ZhCn => format!("大小：{size} | 断点续传：{resume}"),
        }
    }

    pub fn fmt_probe_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => {
                format!("Could not fetch info: {err}. Check the link or network and retry.")
            }
            Locale::ZhCn => format!("探测失败：{err}。请检查链接或网络后重试。"),
        }
    }

    pub fn fmt_host_rule_threads(&self, count: u32) -> String {
        match self.locale {
            Locale::En => format!("{count} threads"),
            Locale::ZhCn => format!("{count} 线程"),
        }
    }

    pub fn fmt_host_rule_speed_kbps(&self, kbps: u64) -> String {
        format!("{kbps} KB/s")
    }

    pub fn fmt_host_rule_matched_banner(&self, host: &str, summary: &str) -> String {
        match self.locale {
            Locale::En => format!("Host rule matched: {host} ({summary})"),
            Locale::ZhCn => format!("已匹配主机规则：{host}（{summary}）"),
        }
    }

    pub fn fmt_host_rules_save_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Failed to save per-host rules: {err}"),
            Locale::ZhCn => format!("保存主机规则失败：{err}"),
        }
    }

    /// Explains that browser-extension data was attached and stays folded under Advanced.
    pub fn fmt_ext_prefill_note(&self, header_count: usize, has_page: bool) -> String {
        match (self.locale, header_count > 0, has_page) {
            (Locale::En, true, true) => format!(
                "From the browser extension: {header_count} request header(s) and a referer page were attached. Review them under Advanced."
            ),
            (Locale::En, true, false) => format!(
                "From the browser extension: {header_count} request header(s) were attached. Review them under Advanced."
            ),
            (Locale::En, false, true) => "From the browser extension: a referer page was attached. Review it under Advanced.".to_string(),
            (Locale::ZhCn, true, true) => format!(
                "来自浏览器扩展：已附带 {header_count} 项请求头与来源页面，可在“高级选项”中查看或修改。"
            ),
            (Locale::ZhCn, true, false) => format!(
                "来自浏览器扩展：已附带 {header_count} 项请求头，可在“高级选项”中查看或修改。"
            ),
            (Locale::ZhCn, false, true) => "来自浏览器扩展：已附带来源页面，可在“高级选项”中查看或修改。".to_string(),
            _ => String::new(),
        }
    }

    pub fn fmt_current_version(&self, version: &str) -> String {
        match self.locale {
            Locale::En => format!("Current version: v{version}"),
            Locale::ZhCn => format!("当前版本：v{version}"),
        }
    }

    pub fn fmt_about_open_failed(&self, detail: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not open: {detail}"),
            Locale::ZhCn => format!("无法打开：{detail}"),
        }
    }

    pub fn fmt_update_available(&self, version: &str) -> String {
        match self.locale {
            Locale::En => format!("New version v{version} is available."),
            Locale::ZhCn => format!("发现新版本 v{version}"),
        }
    }

    pub fn fmt_update_available_with_size(&self, version: &str, size: &str) -> String {
        match self.locale {
            Locale::En => format!("New version v{version} is available ({size})."),
            Locale::ZhCn => format!("发现新版本 v{version}（{size}）"),
        }
    }

    pub fn fmt_update_downloading(&self, percent: u8) -> String {
        match self.locale {
            Locale::En => format!("Downloading update… {percent}%"),
            Locale::ZhCn => format!("正在下载更新… {percent}%"),
        }
    }

    pub fn fmt_update_ready(&self, version: &str) -> String {
        match self.locale {
            Locale::En => format!("Update v{version} is downloaded and ready to install."),
            Locale::ZhCn => format!("新版本 v{version} 已下载，可重启安装"),
        }
    }

    pub fn fmt_update_failed(&self, reason: &str) -> String {
        match self.locale {
            Locale::En => format!("Update failed: {reason}"),
            Locale::ZhCn => format!("更新失败：{reason}"),
        }
    }

    pub fn fmt_progress_window_title(&self, percent: u8, name: &str) -> String {
        format!("{percent}% - {name}")
    }

    pub fn fmt_completed_window_title(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Complete - {name}"),
            Locale::ZhCn => format!("已完成 - {name}"),
        }
    }

    pub fn fmt_speed_with_avg(&self, current: &str, avg: &str) -> String {
        match self.locale {
            Locale::En => format!("{current} (avg {avg})"),
            Locale::ZhCn => format!("{current}（平均 {avg}）"),
        }
    }

    pub fn fmt_segments_count(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{} ({count})", self.progress.segments_title),
            Locale::ZhCn => format!("{}（{count}）", self.progress.segments_title),
        }
    }

    pub fn fmt_status_preparing_pct(&self, pct: u8) -> String {
        match self.locale {
            Locale::En => format!("Preparing file ({pct}%)"),
            Locale::ZhCn => format!("准备文件中（{pct}%）"),
        }
    }

    pub fn fmt_status_retrying(&self, secs: f64) -> String {
        match self.locale {
            Locale::En => format!("Retrying in {secs:.1}s"),
            Locale::ZhCn => format!("{secs:.1} 秒后重试"),
        }
    }

    pub fn fmt_status_error(&self, reason: &str) -> String {
        match self.locale {
            Locale::En => format!("Error: {reason}"),
            Locale::ZhCn => format!("错误：{reason}"),
        }
    }

    pub fn fmt_delete_prompt(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Remove \"{name}\" from the list?"),
            Locale::ZhCn => format!("确定从列表中移除“{name}”？"),
        }
    }

    pub fn fmt_delete_prompt_count(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("Remove the {count} selected downloads from the list?"),
            Locale::ZhCn => format!("确定从列表中移除选中的 {count} 个下载项？"),
        }
    }

    pub fn fmt_delete_unfinished_temp_warning(&self) -> &'static str {
        match self.locale {
            Locale::En => "Temporary files for unfinished downloads will also be deleted.",
            Locale::ZhCn => "未完成任务的本地临时文件将被一并删除。",
        }
    }

    pub fn fmt_browser_extension_submitted(&self, target: &str) -> String {
        match self.locale {
            Locale::En => format!(
                "{target} extension install submitted. Click \"Enable extension\" when {target} prompts; restart {target} if no prompt appears."
            ),
            Locale::ZhCn => format!(
                "已提交 {target} 扩展安装。请在 {target} 弹窗中点击“启用扩展程序”；若未弹出，请重启 {target} 后再查看扩展页。"
            ),
        }
    }

    pub fn fmt_browser_extension_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => {
                format!(
                    "Browser extension setup failed: {err}. Check registry permissions and retry."
                )
            }
            Locale::ZhCn => {
                format!("浏览器扩展安装失败：{err}。请检查注册表权限后重试。")
            }
        }
    }

    pub fn fmt_browser_extension_status(&self, browser: &str, registered: bool) -> String {
        match (self.locale, registered) {
            (Locale::En, true) => {
                format!("{browser}: Extension install submitted, awaiting enable in browser")
            }
            (Locale::En, false) => format!("{browser}: Extension not submitted"),
            (Locale::ZhCn, true) => format!("{browser}：已提交扩展安装，等待浏览器中启用"),
            (Locale::ZhCn, false) => format!("{browser}：未提交扩展安装"),
        }
    }

    pub fn fmt_native_host_installed(&self, target: &str) -> String {
        match self.locale {
            Locale::En => format!("{target} Native Messaging host registered."),
            Locale::ZhCn => format!("已为 {target} 注册原生消息宿主。"),
        }
    }

    pub fn fmt_native_host_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => {
                format!(
                    "Native Messaging setup failed: {err}. Check registry permissions and retry."
                )
            }
            Locale::ZhCn => {
                format!("原生消息宿主操作失败：{err}。请检查注册表权限后重试。")
            }
        }
    }

    pub fn fmt_native_host_status(&self, browser: &str, installed: bool) -> String {
        match (self.locale, installed) {
            (Locale::En, true) => format!("{browser}: Host registered"),
            (Locale::En, false) => format!("{browser}: Not registered"),
            (Locale::ZhCn, true) => format!("{browser}：已注册原生宿主"),
            (Locale::ZhCn, false) => format!("{browser}：未注册"),
        }
    }

    pub fn fmt_browser_all_target(&self) -> &'static str {
        match self.locale {
            Locale::En => "all browsers",
            Locale::ZhCn => "全部浏览器",
        }
    }

    pub fn fmt_invalid_proxy_config(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Invalid proxy settings: {err}. Check host, port, and protocol."),
            Locale::ZhCn => format!("代理设置无效：{err}。请检查地址、端口和协议。"),
        }
    }

    pub fn fmt_autostart_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not update “Start with Windows”: {err}."),
            Locale::ZhCn => format!("无法更新“开机自动启动”设置：{err}。"),
        }
    }

    pub fn fmt_settings_save_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not save settings: {err}."),
            Locale::ZhCn => format!("保存设置失败：{err}。"),
        }
    }

    pub fn fmt_bridge_start_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => {
                format!("Settings saved, but the local HTTP bridge could not start: {err}. Pick another port and apply again.")
            }
            Locale::ZhCn => {
                format!("设置已保存，但本地 HTTP 桥接启动失败：{err}。请更换端口后重新应用。")
            }
        }
    }

    pub fn fmt_moved_to_queue(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Moved to queue \"{queue_name}\"."),
            Locale::ZhCn => format!("已移至队列“{queue_name}”。"),
        }
    }

    pub fn fmt_moved_to_queue_count(&self, count: usize, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Moved {count} items to queue \"{queue_name}\"."),
            Locale::ZhCn => format!("已将 {count} 个项目移至队列“{queue_name}”。"),
        }
    }

    pub fn fmt_removed_item(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Removed \"{name}\"."),
            Locale::ZhCn => format!("已移除“{name}”。"),
        }
    }

    pub fn fmt_removed_items(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("Removed {count} downloads."),
            Locale::ZhCn => format!("已移除 {count} 个下载项。"),
        }
    }

    pub fn fmt_started_item(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Started \"{name}\"."),
            Locale::ZhCn => format!("已开始下载“{name}”。"),
        }
    }

    pub fn fmt_waiting_item(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Added \"{name}\" (waiting for an available slot)."),
            Locale::ZhCn => format!("已添加“{name}”（等待空闲下载槽位）。"),
        }
    }

    pub fn fmt_queued_item(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Queued \"{name}\"."),
            Locale::ZhCn => format!("已加入队列：“{name}”。"),
        }
    }

    pub fn fmt_added_item(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Added \"{name}\"."),
            Locale::ZhCn => format!("已添加“{name}”。"),
        }
    }

    pub fn fmt_add_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not add download: {err}."),
            Locale::ZhCn => format!("添加下载失败：{err}。"),
        }
    }

    pub fn fmt_edit_window_title(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("{} - {name}", self.edit_dialog.title),
            Locale::ZhCn => format!("{} - {name}", self.edit_dialog.title),
        }
    }

    pub fn fmt_edit_captured_note(&self, header_count: usize, has_page: bool) -> String {
        match (self.locale, header_count > 0, has_page) {
            (Locale::En, true, true) => format!(
                "Captured fresh link from browser ({header_count} header(s) and referer page). Review and click Save or Save & Resume."
            ),
            (Locale::En, true, false) => format!(
                "Captured fresh link from browser ({header_count} header(s)). Review and click Save or Save & Resume."
            ),
            (Locale::En, false, true) => {
                "Captured fresh link and referer page from browser. Review and click Save or Save & Resume.".to_string()
            }
            (Locale::En, false, false) => {
                "Captured fresh link from browser. Review and click Save or Save & Resume.".to_string()
            }
            (Locale::ZhCn, true, true) => format!(
                "已从浏览器捕获新链接（附带 {header_count} 项请求头与来源页面），请确认后点击“保存”或“保存并继续”。"
            ),
            (Locale::ZhCn, true, false) => format!(
                "已从浏览器捕获新链接（附带 {header_count} 项请求头），请确认后点击“保存”或“保存并继续”。"
            ),
            (Locale::ZhCn, false, true) => {
                "已从浏览器捕获新链接与来源页面，请确认后点击“保存”或“保存并继续”。".to_string()
            }
            (Locale::ZhCn, false, false) => {
                "已从浏览器捕获新链接，请确认后点击“保存”或“保存并继续”。".to_string()
            }
        }
    }

    pub fn fmt_added_from_browser(&self, id: i64) -> String {
        match self.locale {
            Locale::En => format!("Added download #{id} from browser."),
            Locale::ZhCn => format!("已从浏览器添加下载 #{id}。"),
        }
    }

    pub fn fmt_removed_from_queue(&self) -> String {
        match self.locale {
            Locale::En => "Removed from queue.".to_string(),
            Locale::ZhCn => "已从队列移除。".to_string(),
        }
    }

    pub fn fmt_removed_from_queue_count(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("Removed {count} items from queue."),
            Locale::ZhCn => format!("已从队列移除 {count} 个项目。"),
        }
    }

    pub fn fmt_move_to_queue_failed(&self, queue_name: &str, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not move to queue \"{queue_name}\": {err}."),
            Locale::ZhCn => format!("移至队列“{queue_name}”失败：{err}。"),
        }
    }

    pub fn fmt_remove_from_queue_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not remove from queue: {err}."),
            Locale::ZhCn => format!("从队列移除失败：{err}。"),
        }
    }

    pub fn fmt_reset_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not reset download: {err}."),
            Locale::ZhCn => format!("重置下载失败：{err}。"),
        }
    }

    pub fn fmt_batch_tab_label(&self, count: usize) -> String {
        if count == 0 {
            self.add_dialog.tab_multi.to_string()
        } else {
            match self.locale {
                Locale::En => format!("{} ({count})", self.add_dialog.tab_multi),
                Locale::ZhCn => format!("{}（{count}）", self.add_dialog.tab_multi),
            }
        }
    }

    pub fn fmt_browser_capture_merged(&self, added: usize) -> String {
        match (self.locale, added) {
            (Locale::En, 0) => {
                "Browser capture already in the batch list (0 new links added).".to_string()
            }
            (Locale::En, 1) => "Merged 1 incoming browser link into the batch list.".to_string(),
            (Locale::En, n) => format!("Merged {n} incoming browser links into the batch list."),
            (Locale::ZhCn, 0) => "传入的浏览器链接已在批量列表中（新增 0 条）。".to_string(),
            (Locale::ZhCn, n) => format!("已将 {n} 条传入的浏览器链接合并到批量列表。"),
        }
    }

    pub fn fmt_edit_saved(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Updated link for \"{name}\"."),
            Locale::ZhCn => format!("已更新“{name}”的链接与凭据。"),
        }
    }

    pub fn fmt_edit_saved_and_resumed(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Updated link and resumed \"{name}\"."),
            Locale::ZhCn => format!("已更新“{name}”的链接并继续下载。"),
        }
    }

    pub fn fmt_edit_saved_and_waiting(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Updated link for \"{name}\" (waiting for an available slot)."),
            Locale::ZhCn => format!("已更新“{name}”的链接（等待空闲下载槽位）。"),
        }
    }

    pub fn fmt_edit_save_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not update download: {err}."),
            Locale::ZhCn => format!("更新下载凭据失败：{err}。"),
        }
    }

    pub fn fmt_edit_load_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not load download details: {err}."),
            Locale::ZhCn => format!("无法加载下载详情：{err}。"),
        }
    }

    pub fn fmt_batch_selected_count(&self, selected: usize, total: usize) -> String {
        match self.locale {
            Locale::En => format!("{selected} of {total} selected"),
            Locale::ZhCn => format!("已选 {selected} / {total} 项"),
        }
    }

    pub fn fmt_import_summary(&self, loaded: usize, skipped_invalid: usize) -> String {
        match (self.locale, skipped_invalid > 0) {
            (Locale::En, true) => {
                format!("Loaded {loaded} URL(s) ({skipped_invalid} invalid line(s) skipped).")
            }
            (Locale::En, false) => format!("Loaded {loaded} URL(s)."),
            (Locale::ZhCn, true) => {
                format!("已载入 {loaded} 条链接（已跳过 {skipped_invalid} 行无效内容）。")
            }
            (Locale::ZhCn, false) => format!("已载入 {loaded} 条链接。"),
        }
    }

    pub fn fmt_import_read_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not read file: {err}."),
            Locale::ZhCn => format!("无法读取文件：{err}。"),
        }
    }

    pub fn fmt_wildcard_preview_count(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{count} URL(s) will be generated."),
            Locale::ZhCn => format!("将生成 {count} 条链接。"),
        }
    }

    pub fn fmt_wildcard_limit_exceeded(&self, count: usize, max: usize) -> String {
        match self.locale {
            Locale::En => format!(
                "Range expands to {count} items, exceeding the maximum of {max} URLs per batch."
            ),
            Locale::ZhCn => {
                format!("当前范围将展开 {count} 项，已超过单批最多 {max} 条链接的限制。")
            }
        }
    }

    pub fn fmt_batch_item_attachments(
        &self,
        header_count: usize,
        has_page: bool,
        is_hls: bool,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if header_count > 0 {
            parts.push(match self.locale {
                Locale::En => format!("{header_count} header(s)"),
                Locale::ZhCn => format!("{header_count} 项请求头"),
            });
        }
        if has_page {
            parts.push(match self.locale {
                Locale::En => "referer page".to_string(),
                Locale::ZhCn => "来源页面".to_string(),
            });
        }
        if is_hls {
            parts.push("HLS".to_string());
        }
        parts.join(", ")
    }

    pub fn fmt_batch_add_summary(
        &self,
        kind: BatchAddKind,
        added: usize,
        waiting: usize,
        start_failed: usize,
        add_failed: usize,
    ) -> String {
        match kind {
            BatchAddKind::StartNow => {
                let started = added.saturating_sub(start_failed).saturating_sub(waiting);
                match self.locale {
                    Locale::En => {
                        let mut parts = Vec::new();
                        if started > 0 {
                            parts.push(format!("Started {started} download(s)"));
                            if waiting > 0 {
                                parts.push(format!("{waiting} waiting"));
                            }
                        } else if waiting > 0 {
                            parts.push(format!("{waiting} download(s) waiting"));
                        } else {
                            parts.push(format!("Added {added} download(s)"));
                        }
                        if start_failed > 0 {
                            parts.push(format!("{start_failed} failed to start"));
                        }
                        if add_failed > 0 {
                            parts.push(format!("{add_failed} failed to add"));
                        }
                        format!("{}.", parts.join("; "))
                    }
                    Locale::ZhCn => {
                        let mut parts = Vec::new();
                        if started > 0 {
                            parts.push(format!("已开始 {started} 个下载任务"));
                            if waiting > 0 {
                                parts.push(format!("{waiting} 个等待中"));
                            }
                        } else if waiting > 0 {
                            parts.push(format!("{waiting} 个下载任务等待中"));
                        } else {
                            parts.push(format!("已添加 {added} 个下载任务"));
                        }
                        if start_failed > 0 {
                            parts.push(format!("{start_failed} 个启动失败"));
                        }
                        if add_failed > 0 {
                            parts.push(format!("{add_failed} 个添加失败"));
                        }
                        format!("{}。", parts.join("，"))
                    }
                }
            }
            BatchAddKind::AddToQueue => match (self.locale, add_failed > 0) {
                (Locale::En, false) => format!("Queued {added} download(s)."),
                (Locale::En, true) => {
                    format!("Queued {added} download(s); {add_failed} failed.")
                }
                (Locale::ZhCn, false) => format!("已加入队列 {added} 个下载任务。"),
                (Locale::ZhCn, true) => {
                    format!("已加入队列 {added} 个下载任务，{add_failed} 个失败。")
                }
            },
            BatchAddKind::DownloadLater => match (self.locale, add_failed > 0) {
                (Locale::En, false) => format!("Added {added} download(s)."),
                (Locale::En, true) => {
                    format!("Added {added} download(s); {add_failed} failed.")
                }
                (Locale::ZhCn, false) => format!("已添加 {added} 个下载任务。"),
                (Locale::ZhCn, true) => {
                    format!("已添加 {added} 个下载任务，{add_failed} 个失败。")
                }
            },
        }
    }

    pub fn fmt_batch_start_all_failed(&self, added: usize, add_failed: usize, err: &str) -> String {
        match (self.locale, add_failed > 0) {
            (Locale::En, false) => {
                format!("Added {added} download(s), but none could start: {err}.")
            }
            (Locale::En, true) => {
                format!(
                    "Added {added} download(s), but none could start ({add_failed} failed to add): {err}."
                )
            }
            (Locale::ZhCn, false) => {
                format!("已添加 {added} 个下载任务，但均未能启动：{err}。")
            }
            (Locale::ZhCn, true) => {
                format!(
                    "已添加 {added} 个下载任务，但均未能启动（{add_failed} 个添加失败）：{err}。"
                )
            }
        }
    }

    pub fn fmt_queue_scheduled_started(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Scheduled queue \"{queue_name}\" started."),
            Locale::ZhCn => format!("定时队列“{queue_name}”已启动。"),
        }
    }

    pub fn fmt_queue_scheduled_stopped(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Scheduled queue \"{queue_name}\" stopped."),
            Locale::ZhCn => format!("定时队列“{queue_name}”已停止。"),
        }
    }

    pub fn fmt_queue_completed_empty(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Queue \"{queue_name}\" finished and stopped."),
            Locale::ZhCn => format!("队列“{queue_name}”已完成并停止。"),
        }
    }

    pub fn fmt_reset_prompt(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Reset \"{name}\" and restart from 0%?"),
            Locale::ZhCn => format!("确定重置“{name}”并从 0% 重新开始？"),
        }
    }

    pub fn fmt_delete_queue_prompt(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Delete queue \"{name}\"?"),
            Locale::ZhCn => format!("确定删除队列“{name}”？"),
        }
    }

    pub fn fmt_delete_queue_impact(&self, item_count: usize, is_running: bool) -> String {
        match (self.locale, is_running, item_count > 0) {
            (Locale::En, true, true) => format!(
                "This queue is currently running and contains {item_count} download(s). It will be stopped and its items will be unassigned from the queue."
            ),
            (Locale::En, true, false) => {
                "This queue is currently running and will be stopped.".to_string()
            }
            (Locale::En, false, true) => format!(
                "This queue contains {item_count} download(s). They will be unassigned from the queue (downloads themselves are kept)."
            ),
            (Locale::En, false, false) => {
                "This empty queue and its schedule settings will be removed.".to_string()
            }
            (Locale::ZhCn, true, true) => format!(
                "该队列正在运行，包含 {item_count} 个下载项。删除后队列将停止，其中的任务将移出该队列。"
            ),
            (Locale::ZhCn, true, false) => "该队列正在运行，删除后将停止。".to_string(),
            (Locale::ZhCn, false, true) => format!(
                "该队列包含 {item_count} 个下载项。删除后这些任务将移出该队列（下载任务本身会保留）。"
            ),
            (Locale::ZhCn, false, false) => "该空队列及其定时计划设置将被删除。".to_string(),
        }
    }

    pub fn fmt_delete_category_prompt(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Delete category \"{name}\"?"),
            Locale::ZhCn => format!("确定删除分类“{name}”？"),
        }
    }

    pub fn fmt_delete_category_impact(&self, item_count: usize) -> String {
        match (self.locale, item_count > 0) {
            (Locale::En, true) => format!(
                "{item_count} download(s) in this category will become uncategorized. Downloaded files will not be deleted."
            ),
            (Locale::En, false) => {
                "This category has no assigned downloads and will be removed.".to_string()
            }
            (Locale::ZhCn, true) => format!(
                "此分类下的 {item_count} 个下载项将变为未分类，本地文件不会被删除。"
            ),
            (Locale::ZhCn, false) => "此分类下没有关联的下载项，确认后将被删除。".to_string(),
        }
    }

    pub fn fmt_batch_cleared(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("Cleared {count} item(s) from the batch list."),
            Locale::ZhCn => format!("已从批量列表中清空 {count} 项。"),
        }
    }

    pub fn fmt_batch_row_removed(&self, name: &str) -> String {
        match self.locale {
            Locale::En => format!("Removed \"{name}\" from the batch list."),
            Locale::ZhCn => format!("已从批量列表中移除“{name}”。"),
        }
    }

    pub fn fmt_batch_collision_tooltip(&self, path: &str) -> String {
        match self.locale {
            Locale::En => format!("Duplicate destination path: {path}"),
            Locale::ZhCn => format!("保存路径冲突：{path}"),
        }
    }

    pub fn fmt_batch_collision_banner(
        &self,
        colliding_rows: usize,
        strategy: abdm_core::OnDuplicateStrategy,
    ) -> String {
        let hint = match strategy {
            abdm_core::OnDuplicateStrategy::AddNumber => {
                self.add_dialog.dup_strategy_hint_add_number
            }
            abdm_core::OnDuplicateStrategy::Override => self.add_dialog.dup_strategy_hint_override,
            abdm_core::OnDuplicateStrategy::Abort => self.add_dialog.dup_strategy_hint_abort,
        };
        match self.locale {
            Locale::En => format!(
                "{colliding_rows} selected item(s) resolve to the same destination path. {hint}"
            ),
            Locale::ZhCn => format!("有 {colliding_rows} 个已选项目指向相同的保存路径。{hint}"),
        }
    }

    pub fn power_action_label(&self, action: abdm_core::PowerAction) -> &'static str {
        match action {
            abdm_core::PowerAction::None => self.power.action_none,
            abdm_core::PowerAction::Shutdown => self.power.action_shutdown,
            abdm_core::PowerAction::Sleep => self.power.action_sleep,
            abdm_core::PowerAction::Hibernate => self.power.action_hibernate,
        }
    }

    pub fn fmt_power_status_chip(&self, action: abdm_core::PowerAction) -> String {
        let label = self.power_action_label(action);
        match self.locale {
            Locale::En => format!("{}: {label}", self.power.status_chip_prefix),
            Locale::ZhCn => format!("{}：{label}", self.power.status_chip_prefix),
        }
    }

    pub fn fmt_power_countdown_heading(&self, action: abdm_core::PowerAction, secs: u64) -> String {
        let label = self.power_action_label(action);
        match self.locale {
            Locale::En => format!("{label} in {secs}s"),
            Locale::ZhCn => format!("{secs} 秒后{label}"),
        }
    }

    pub fn fmt_power_trigger_queue_completed(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Trigger: Queue \"{queue_name}\" finished."),
            Locale::ZhCn => format!("触发原因：队列“{queue_name}”已完成。"),
        }
    }

    pub fn fmt_power_trigger_queue_end_time(&self, queue_name: &str) -> String {
        match self.locale {
            Locale::En => {
                format!("Trigger: Queue \"{queue_name}\" reached its scheduled end time.")
            }
            Locale::ZhCn => format!("触发原因：队列“{queue_name}”已到达计划结束时间。"),
        }
    }

    pub fn fmt_power_trigger_download_completed(&self, download_name: &str) -> String {
        match self.locale {
            Locale::En => format!("Trigger: Download \"{download_name}\" finished."),
            Locale::ZhCn => format!("触发原因：下载“{download_name}”已完成。"),
        }
    }

    pub fn fmt_power_active_downloads_warning(&self, active_count: usize) -> String {
        match self.locale {
            Locale::En => {
                if active_count == 1 {
                    "1 other download is still active. You can cancel or wait until all downloads finish.".to_string()
                } else {
                    format!("{active_count} other downloads are still active. You can cancel or wait until all downloads finish.")
                }
            }
            Locale::ZhCn => format!(
                "仍有 {active_count} 个活动下载任务正在进行。您可以取消，或推迟到所有下载完成后再执行。"
            ),
        }
    }

    pub fn fmt_power_deferred_toast(&self, action: abdm_core::PowerAction) -> String {
        let label = self.power_action_label(action);
        match self.locale {
            Locale::En => format!("{label} deferred until all active downloads finish."),
            Locale::ZhCn => format!("已推迟“{label}”，将在所有活动下载完成后执行。"),
        }
    }

    pub fn fmt_power_action_failed(&self, action: abdm_core::PowerAction, detail: &str) -> String {
        let label = self.power_action_label(action);
        match self.locale {
            Locale::En => format!("Could not run {label}: {detail}"),
            Locale::ZhCn => format!("无法执行“{label}”：{detail}"),
        }
    }

    pub fn fmt_power_tray_notification(&self, action: abdm_core::PowerAction, secs: u64) -> String {
        let label = self.power_action_label(action);
        match self.locale {
            Locale::En => format!("Windows will {label} in {secs} seconds. Click Cancel in the alert window to abort."),
            Locale::ZhCn => format!("系统将在 {secs} 秒后执行“{label}”，可在倒计时窗口中点击取消。"),
        }
    }

    pub fn fmt_menu_verify_checksum_count(&self, count: usize) -> String {
        if count <= 1 {
            return self.table.menu_verify_checksum.to_string();
        }
        match self.locale {
            Locale::En => format!("{} ({count})", self.table.menu_verify_checksum),
            Locale::ZhCn => format!("{}（{count}）", self.table.menu_verify_checksum),
        }
    }

    pub fn fmt_checksum_window_title(&self, count: usize) -> String {
        if count <= 1 {
            return self.checksum.title.to_string();
        }
        match self.locale {
            Locale::En => format!("{} ({count} files)", self.checksum.title),
            Locale::ZhCn => format!("{}（{count} 个文件）", self.checksum.title),
        }
    }

    pub fn fmt_checksum_checking_pct(&self, percent: u8) -> String {
        match self.locale {
            Locale::En => format!("{} ({percent}%)", self.checksum.status_checking),
            Locale::ZhCn => format!("{}（{percent}%）", self.checksum.status_checking),
        }
    }

    pub fn fmt_checksum_save_failed(&self, err: &str) -> String {
        match self.locale {
            Locale::En => format!("Could not save checksum: {err}"),
            Locale::ZhCn => format!("无法保存校验和：{err}"),
        }
    }

    pub fn fmt_checksum_algorithm_mismatch_detail(&self, expected: &str, computed: &str) -> String {
        match self.locale {
            Locale::En => {
                format!(
                    "Expected checksum uses {expected}, but the file was hashed with {computed}."
                )
            }
            Locale::ZhCn => {
                format!("预期校验和为 {expected}，但当前文件按 {computed} 计算。")
            }
        }
    }

    pub fn fmt_checksum_recheck_with(&self, algorithm: &str) -> String {
        match self.locale {
            Locale::En => format!("Re-check with {algorithm}"),
            Locale::ZhCn => format!("改用 {algorithm} 重新校验"),
        }
    }

    pub fn fmt_queue_items_tab(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{} ({count})", self.queue.tab_items),
            Locale::ZhCn => format!("{}（{count}）", self.queue.tab_items),
        }
    }

    pub fn fmt_queue_stale_item(&self, id: i64) -> String {
        match self.locale {
            Locale::En => format!("Download #{id}"),
            Locale::ZhCn => format!("下载 #{id}"),
        }
    }

    pub fn fmt_notify_completed_batch(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{count} downloads completed."),
            Locale::ZhCn => format!("{count} 个下载任务已完成。"),
        }
    }

    pub fn fmt_notify_error_body(&self, name: &str, reason: &str) -> String {
        match self.locale {
            Locale::En => format!("{name}: {reason}"),
            Locale::ZhCn => format!("{name}：{reason}"),
        }
    }

    pub fn fmt_notify_error_batch(&self, count: usize) -> String {
        match self.locale {
            Locale::En => format!("{count} downloads failed."),
            Locale::ZhCn => format!("{count} 个下载任务失败。"),
        }
    }
}
