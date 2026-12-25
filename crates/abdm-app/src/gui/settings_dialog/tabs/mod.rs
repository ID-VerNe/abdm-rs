//! Settings tab content, ordered by task frequency and cognitive grouping:
//! primary/identity settings first, frequent behavior next, advanced or
//! destructive options last.

mod browser;
mod download;
mod general;
mod network;
mod windows;

pub(super) use browser::render_browser_tab;
pub(super) use download::render_download_tab;
pub(super) use general::render_general_tab;
pub(super) use network::render_network_tab;
pub(super) use windows::render_windows_tab;

use egui::RichText;

use crate::theme::ThemePalette;

/// Vertical breathing room between two section groups.
const SECTION_GAP: f32 = 14.0;
/// Vertical gap between tightly related controls inside one group.
const ITEM_GAP: f32 = 6.0;

fn hint_label(ui: &mut egui::Ui, text: &str, p: ThemePalette) {
    ui.add(egui::Label::new(RichText::new(text).small().color(p.muted)).wrap());
}
