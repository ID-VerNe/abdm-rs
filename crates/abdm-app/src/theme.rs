use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke,
    TextStyle, Visuals,
};

/// Shared corner radius for every in-panel control and surface:
/// buttons, inputs, pills, chips, tabs, badges, cards, banners, progress bars and sidebar rows.
pub const CONTROL_CORNER_RADIUS: u8 = 6;
/// Shared height for standard buttons, tabs and control badges so adjacent
/// controls line up on the same baseline across dialogs and panels.
pub const CONTROL_HEIGHT: f32 = 28.0;
/// Shared corner radius for elevated overlay containers (windows and menus).
pub const CONTAINER_CORNER_RADIUS: u8 = 8;

/// User-facing theme preference persisted in `AppSettings.theme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
    Obsidian,
    DeepOcean,
}

impl ThemePreference {
    pub const ALL: [ThemePreference; 5] = [
        ThemePreference::System,
        ThemePreference::Dark,
        ThemePreference::Light,
        ThemePreference::Obsidian,
        ThemePreference::DeepOcean,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ThemePreference::System => "system",
            ThemePreference::Dark => "dark",
            ThemePreference::Light => "light",
            ThemePreference::Obsidian => "obsidian",
            ThemePreference::DeepOcean => "deep_ocean",
        }
    }

    /// Parses persisted theme IDs with backward compatibility for legacy values.
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "system" | "auto" => ThemePreference::System,
            "light" | "light_gray" => ThemePreference::Light,
            "obsidian" | "black" => ThemePreference::Obsidian,
            "deep_ocean" | "deepocean" => ThemePreference::DeepOcean,
            "dark" => ThemePreference::Dark,
            _ => ThemePreference::Dark,
        }
    }

    /// Resolves `System` against the OS dark-mode signal (`None` falls back to `Dark`).
    pub fn resolve(self, system_is_dark: Option<bool>) -> AppThemeKind {
        match self {
            ThemePreference::System => {
                if system_is_dark == Some(false) {
                    AppThemeKind::Light
                } else {
                    AppThemeKind::Dark
                }
            }
            ThemePreference::Dark => AppThemeKind::Dark,
            ThemePreference::Light => AppThemeKind::Light,
            ThemePreference::Obsidian => AppThemeKind::Obsidian,
            ThemePreference::DeepOcean => AppThemeKind::DeepOcean,
        }
    }
}

/// Concrete resolved theme palette variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppThemeKind {
    Dark,
    Light,
    Obsidian,
    DeepOcean,
}

#[cfg(test)]
impl AppThemeKind {
    pub const ALL: [AppThemeKind; 4] = [
        AppThemeKind::Dark,
        AppThemeKind::Light,
        AppThemeKind::Obsidian,
        AppThemeKind::DeepOcean,
    ];
}

/// Layered, WCAG AA-checked color palette for every resolved theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_light: bool,
    // Brand & interactive accents
    pub primary: Color32,
    pub primary_hover: Color32,
    pub primary_variant: Color32,
    pub on_primary: Color32,
    // Surface hierarchy: panel_alt (recessed) -> background (canvas) -> surface -> surface_elevated
    pub background: Color32,
    pub on_background: Color32,
    pub panel_alt: Color32,
    pub surface: Color32,
    pub on_surface: Color32,
    pub surface_elevated: Color32,
    // Interaction states & chrome
    pub hover_bg: Color32,
    pub selected_bg: Color32,
    pub divider: Color32,
    /// Decorative surface/card outline (subtle, non-interactive).
    pub border: Color32,
    /// Interactive control boundary (>= 3:1 contrast against adjacent surfaces, WCAG 1.4.11).
    pub control_border: Color32,
    pub focus_ring: Color32,
    // Semantic foregrounds (WCAG AA >= 4.5:1 on surfaces & matching *_bg)
    pub error: Color32,
    pub on_error: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub info: Color32,
    pub muted: Color32,
    // Tinted semantic badge / banner backgrounds
    pub success_bg: Color32,
    pub warning_bg: Color32,
    pub error_bg: Color32,
    pub info_bg: Color32,
    pub neutral_bg: Color32,
}

impl ThemePalette {
    pub fn for_kind(kind: AppThemeKind) -> Self {
        match kind {
            AppThemeKind::Dark => Self {
                is_light: false,
                // Brand primary for dark surfaces: the brand hue (#14517a, 204 deg)
                // lifted to #4a9bd0 with deep ink (#0b1a24) on top: 5.80:1 text
                // contrast, 5.41:1 against the #1f1f1f canvas and 4.52:1 against
                // elevated surfaces (all >= 3:1 non-text, >= 4.5:1 text).
                primary: Color32::from_rgb(0x4A, 0x9B, 0xD0),
                primary_hover: Color32::from_rgb(0x6B, 0xB6, 0xE3),
                primary_variant: Color32::from_rgb(0x7C, 0xC4, 0xF0),
                on_primary: Color32::from_rgb(0x0B, 0x1A, 0x24),
                background: Color32::from_rgb(0x1F, 0x1F, 0x1F),
                on_background: Color32::from_rgb(0xEC, 0xEC, 0xEC),
                panel_alt: Color32::from_rgb(0x19, 0x19, 0x19),
                surface: Color32::from_rgb(0x26, 0x26, 0x26),
                on_surface: Color32::from_rgb(0xF2, 0xF2, 0xF2),
                surface_elevated: Color32::from_rgb(0x2D, 0x2D, 0x2D),
                hover_bg: Color32::from_rgb(0x36, 0x36, 0x36),
                selected_bg: Color32::from_rgb(0x1E, 0x3F, 0x5A),
                divider: Color32::from_rgb(0x34, 0x34, 0x34),
                border: Color32::from_rgb(0x46, 0x46, 0x46),
                control_border: Color32::from_rgb(0x90, 0x90, 0x90),
                focus_ring: Color32::from_rgb(0x7C, 0xC4, 0xF0),
                error: Color32::from_rgb(0xFC, 0xA5, 0xA5),
                on_error: Color32::WHITE,
                success: Color32::from_rgb(0x6E, 0xE7, 0xA0),
                warning: Color32::from_rgb(0xFC, 0xD3, 0x6A),
                info: Color32::from_rgb(0x7D, 0xD3, 0xFC),
                muted: Color32::from_rgb(0xA8, 0xA8, 0xA8),
                success_bg: Color32::from_rgb(0x15, 0x33, 0x24),
                warning_bg: Color32::from_rgb(0x36, 0x2A, 0x12),
                error_bg: Color32::from_rgb(0x3B, 0x1A, 0x1D),
                info_bg: Color32::from_rgb(0x15, 0x2E, 0x42),
                neutral_bg: Color32::from_rgb(0x30, 0x30, 0x30),
            },
            AppThemeKind::Light => Self {
                is_light: true,
                // Brand primary #14517a with white text: 8.44:1 contrast (WCAG AAA);
                // hover #0f415f keeps white text at 10.82:1.
                primary: Color32::from_rgb(0x14, 0x51, 0x7A),
                primary_hover: Color32::from_rgb(0x0F, 0x41, 0x5F),
                primary_variant: Color32::from_rgb(0x14, 0x51, 0x7A),
                on_primary: Color32::WHITE,
                background: Color32::WHITE,
                on_background: Color32::from_rgb(0x18, 0x20, 0x2C),
                panel_alt: Color32::from_rgb(0xF3, 0xF5, 0xF8),
                surface: Color32::from_rgb(0xEA, 0xEF, 0xF4),
                on_surface: Color32::from_rgb(0x18, 0x20, 0x2C),
                surface_elevated: Color32::WHITE,
                hover_bg: Color32::from_rgb(0xE1, 0xE7, 0xEE),
                selected_bg: Color32::from_rgb(0xD7, 0xE5, 0xF0),
                divider: Color32::from_rgb(0xE2, 0xE8, 0xF0),
                border: Color32::from_rgb(0xC6, 0xCF, 0xDC),
                control_border: Color32::from_rgb(0x76, 0x82, 0x91),
                focus_ring: Color32::from_rgb(0x14, 0x51, 0x7A),
                error: Color32::from_rgb(0xB9, 0x1C, 0x1C),
                on_error: Color32::WHITE,
                success: Color32::from_rgb(0x16, 0x65, 0x34),
                warning: Color32::from_rgb(0x85, 0x4D, 0x0E),
                info: Color32::from_rgb(0x07, 0x59, 0x85),
                muted: Color32::from_rgb(0x4F, 0x5D, 0x6E),
                success_bg: Color32::from_rgb(0xDC, 0xFC, 0xE7),
                warning_bg: Color32::from_rgb(0xFE, 0xF3, 0xC7),
                error_bg: Color32::from_rgb(0xFE, 0xE2, 0xE2),
                info_bg: Color32::from_rgb(0xE0, 0xF2, 0xFE),
                neutral_bg: Color32::from_rgb(0xE6, 0xEC, 0xF2),
            },
            AppThemeKind::Obsidian => Self {
                is_light: false,
                primary: Color32::from_rgb(0x22, 0x74, 0xA8),
                primary_hover: Color32::from_rgb(0x1A, 0x60, 0x8C),
                primary_variant: Color32::from_rgb(0x7C, 0xC4, 0xFA),
                on_primary: Color32::WHITE,
                background: Color32::from_rgb(0x0E, 0x0F, 0x14),
                on_background: Color32::from_rgb(0xE4, 0xE6, 0xEE),
                panel_alt: Color32::from_rgb(0x14, 0x16, 0x1D),
                surface: Color32::from_rgb(0x1B, 0x1E, 0x28),
                on_surface: Color32::from_rgb(0xF2, 0xF4, 0xF8),
                surface_elevated: Color32::from_rgb(0x22, 0x26, 0x33),
                hover_bg: Color32::from_rgb(0x2A, 0x2F, 0x3F),
                selected_bg: Color32::from_rgb(0x1A, 0x31, 0x47),
                divider: Color32::from_rgb(0x24, 0x28, 0x36),
                border: Color32::from_rgb(0x36, 0x3C, 0x50),
                control_border: Color32::from_rgb(0x7B, 0x83, 0xA0),
                focus_ring: Color32::from_rgb(0x7C, 0xC4, 0xFA),
                error: Color32::from_rgb(0xFD, 0xA4, 0xAF),
                on_error: Color32::WHITE,
                success: Color32::from_rgb(0x86, 0xEF, 0xAC),
                warning: Color32::from_rgb(0xFD, 0xE0, 0x8D),
                info: Color32::from_rgb(0x7D, 0xD3, 0xFC),
                muted: Color32::from_rgb(0x9E, 0xA5, 0xBA),
                success_bg: Color32::from_rgb(0x12, 0x2B, 0x1E),
                warning_bg: Color32::from_rgb(0x33, 0x25, 0x10),
                error_bg: Color32::from_rgb(0x37, 0x16, 0x1B),
                info_bg: Color32::from_rgb(0x12, 0x2A, 0x3D),
                neutral_bg: Color32::from_rgb(0x23, 0x27, 0x34),
            },
            AppThemeKind::DeepOcean => Self {
                is_light: false,
                primary: Color32::from_rgb(0x1F, 0x73, 0xA6),
                primary_hover: Color32::from_rgb(0x18, 0x5E, 0x89),
                primary_variant: Color32::from_rgb(0x7A, 0xC6, 0xFA),
                on_primary: Color32::WHITE,
                background: Color32::from_rgb(0x10, 0x1A, 0x24),
                on_background: Color32::from_rgb(0xE5, 0xEE, 0xF7),
                panel_alt: Color32::from_rgb(0x15, 0x22, 0x30),
                surface: Color32::from_rgb(0x1C, 0x2C, 0x3C),
                on_surface: Color32::from_rgb(0xF0, 0xF6, 0xFC),
                surface_elevated: Color32::from_rgb(0x24, 0x37, 0x4A),
                hover_bg: Color32::from_rgb(0x2B, 0x41, 0x57),
                selected_bg: Color32::from_rgb(0x1D, 0x3E, 0x5C),
                divider: Color32::from_rgb(0x25, 0x38, 0x4B),
                border: Color32::from_rgb(0x36, 0x50, 0x69),
                control_border: Color32::from_rgb(0x71, 0x90, 0xAE),
                focus_ring: Color32::from_rgb(0x7A, 0xC6, 0xFA),
                error: Color32::from_rgb(0xFC, 0xA5, 0xA5),
                on_error: Color32::WHITE,
                success: Color32::from_rgb(0x6E, 0xE7, 0xB7),
                warning: Color32::from_rgb(0xFC, 0xD3, 0x6A),
                info: Color32::from_rgb(0x7D, 0xD3, 0xFC),
                muted: Color32::from_rgb(0xA1, 0xB6, 0xCC),
                success_bg: Color32::from_rgb(0x12, 0x33, 0x2B),
                warning_bg: Color32::from_rgb(0x36, 0x2B, 0x14),
                error_bg: Color32::from_rgb(0x3A, 0x1C, 0x21),
                info_bg: Color32::from_rgb(0x14, 0x32, 0x48),
                neutral_bg: Color32::from_rgb(0x22, 0x34, 0x46),
            },
        }
    }

    /// Deep crimson button fill paired with `on_error` (white) for >= 4.5:1 destructive CTAs.
    pub fn danger_fill(self) -> Color32 {
        if self.is_light {
            self.error
        } else {
            Color32::from_rgb(0xB9, 0x1C, 0x1C)
        }
    }

    /// Hover fill for destructive CTAs.
    pub fn danger_hover_fill(self) -> Color32 {
        Color32::from_rgb(0x99, 0x1B, 0x1B)
    }

    /// Picks the higher-contrast foreground token (white or the theme's dark ink)
    /// for text drawn on top of a saturated fill such as a progress bar segment.
    pub fn readable_on(self, fill: Color32) -> Color32 {
        let dark_ink = if self.is_light {
            self.on_background
        } else {
            self.background
        };
        if contrast_ratio(self.on_primary, fill) >= contrast_ratio(dark_ink, fill) {
            self.on_primary
        } else {
            dark_ink
        }
    }
}

/// Builds the egui [`Visuals`] for a palette.
fn visuals_for_palette(p: ThemePalette) -> Visuals {
    let mut visuals = if p.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };

    visuals.dark_mode = !p.is_light;
    visuals.override_text_color = None;
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    visuals.panel_fill = p.background;
    visuals.window_fill = p.surface_elevated;
    visuals.faint_bg_color = p.panel_alt;
    visuals.extreme_bg_color = if p.is_light {
        Color32::WHITE
    } else {
        p.panel_alt
    };
    visuals.striped = true;
    visuals.button_frame = true;
    visuals.hyperlink_color = p.primary_variant;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.error;
    visuals.resize_corner_size = 10.0;
    visuals.handle_shape = egui::style::HandleShape::Circle;

    visuals.selection.bg_fill = p.selected_bg;
    visuals.selection.stroke = Stroke::new(1.5_f32, p.focus_ring);

    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.window_corner_radius = CornerRadius::same(CONTAINER_CORNER_RADIUS);
    visuals.menu_corner_radius = CornerRadius::same(CONTAINER_CORNER_RADIUS);

    visuals.window_shadow = if p.is_light {
        Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(26),
        }
    } else {
        Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(110),
        }
    };
    visuals.popup_shadow = if p.is_light {
        Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(22),
        }
    } else {
        Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(90),
        }
    };

    visuals.widgets.noninteractive.bg_fill = p.background;
    visuals.widgets.noninteractive.weak_bg_fill = p.panel_alt;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.divider);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.on_background);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    visuals.widgets.inactive.bg_fill = p.surface;
    visuals.widgets.inactive.weak_bg_fill = p.surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.control_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    visuals.widgets.hovered.bg_fill = p.hover_bg;
    visuals.widgets.hovered.weak_bg_fill = p.hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.primary_variant);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    visuals.widgets.active.bg_fill = p.selected_bg;
    visuals.widgets.active.weak_bg_fill = p.selected_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, p.focus_ring);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.active.corner_radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    visuals.widgets.open.bg_fill = p.surface_elevated;
    visuals.widgets.open.weak_bg_fill = p.surface_elevated;
    visuals.widgets.open.bg_stroke = Stroke::new(1.5_f32, p.focus_ring);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.on_surface);
    visuals.widgets.open.corner_radius = CornerRadius::same(CONTROL_CORNER_RADIUS);

    visuals
}

/// Applies the resolved theme visuals, typographic scale, spacing, and scrollbar styling.
///
/// Writes the same metrics/typography into both egui style slots and pins the
/// active theme, so toggling dark/light or an OS theme change can never swap
/// in a differently-configured style slot and shift the layout.
pub fn apply_theme(ctx: &egui::Context, kind: AppThemeKind) -> ThemePalette {
    let p = ThemePalette::for_kind(kind);
    let active_theme = if p.is_light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    let mut style = (*ctx.style_of(active_theme)).clone();
    style.visuals = visuals_for_palette(p);

    // Static UI text (labels, headings, captions, table cells) must never enter
    // text-selection mode; editable TextEdit fields keep their own selection.
    style.interaction.selectable_labels = false;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.interact_size = egui::vec2(44.0, CONTROL_HEIGHT);
    style.spacing.indent = 18.0;

    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 7.0,
        floating_width: 5.0,
        floating_allocated_width: 0.0,
        bar_inner_margin: 2.0,
        bar_outer_margin: 2.0,
        foreground_color: true,
        dormant_background_opacity: 0.0,
        active_background_opacity: if p.is_light { 0.10 } else { 0.16 },
        interact_background_opacity: if p.is_light { 0.18 } else { 0.25 },
        dormant_handle_opacity: 0.18,
        active_handle_opacity: 0.55,
        interact_handle_opacity: 0.85,
        ..egui::style::ScrollStyle::floating()
    };

    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(active_theme);
    p
}

/// Configure crisp Latin + CJK fallback fonts from the Windows system fonts directory.
pub fn configure_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let win_fonts = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
        .join("Fonts");

    let latin_candidates = ["segoeui.ttf", "arial.ttf"];
    for name in latin_candidates {
        let path = win_fonts.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            tracing::debug!(font = %path.display(), "Loaded system UI font");
            fonts
                .font_data
                .insert("win_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "win_ui".to_owned());
            }
            break;
        }
    }

    let cjk_candidates = ["msyh.ttc", "msyh.ttf", "simhei.ttf", "YuGothR.ttc"];
    for name in cjk_candidates {
        let path = win_fonts.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            tracing::debug!(font = %path.display(), "Loaded CJK fallback font");
            fonts
                .font_data
                .insert("win_cjk".to_owned(), Arc::new(FontData::from_owned(bytes)));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                let insert_at = if fam.first().is_some_and(|s| s == "win_ui") {
                    1
                } else {
                    0
                };
                fam.insert(insert_at, "win_cjk".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.push("win_cjk".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

fn srgb_channel_to_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Computes WCAG 2.1 relative luminance for an opaque sRGB `Color32` in `[0.0, 1.0]`.
pub fn relative_luminance(color: Color32) -> f32 {
    let r = srgb_channel_to_linear(color.r());
    let g = srgb_channel_to_linear(color.g());
    let b = srgb_channel_to_linear(color.b());
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Computes the WCAG 2.1 contrast ratio (`1.0` to `21.0`) between two opaque colors.
pub fn contrast_ratio(fg: Color32, bg: Color32) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (lighter + 0.05) / (darker + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WCAG_AA_TEXT: f32 = 4.5;

    #[test]
    fn theme_preference_roundtrip_and_resolution() {
        for pref in ThemePreference::ALL {
            assert_eq!(ThemePreference::from_id(pref.id()), pref);
        }
        assert_eq!(ThemePreference::from_id("auto"), ThemePreference::System);
        assert_eq!(
            ThemePreference::from_id("light_gray"),
            ThemePreference::Light
        );
        assert_eq!(ThemePreference::from_id("black"), ThemePreference::Obsidian);
        assert_eq!(
            ThemePreference::from_id("deepocean"),
            ThemePreference::DeepOcean
        );
        assert_eq!(
            ThemePreference::from_id("unknown_theme"),
            ThemePreference::Dark
        );

        assert_eq!(
            ThemePreference::System.resolve(Some(false)),
            AppThemeKind::Light
        );
        assert_eq!(
            ThemePreference::System.resolve(Some(true)),
            AppThemeKind::Dark
        );
        assert_eq!(ThemePreference::System.resolve(None), AppThemeKind::Dark);
        assert_eq!(
            ThemePreference::Light.resolve(Some(true)),
            AppThemeKind::Light
        );
        assert_eq!(
            ThemePreference::Obsidian.resolve(Some(false)),
            AppThemeKind::Obsidian
        );
        assert_eq!(
            ThemePreference::DeepOcean.resolve(Some(false)),
            AppThemeKind::DeepOcean
        );
    }

    #[test]
    fn wcag_contrast_math_reference_values() {
        let bw = contrast_ratio(Color32::BLACK, Color32::WHITE);
        assert!((bw - 21.0).abs() < 0.05, "expected ~21:1, got {bw:.2}");
        let same = contrast_ratio(
            Color32::from_rgb(0x47, 0x91, 0xBF),
            Color32::from_rgb(0x47, 0x91, 0xBF),
        );
        assert!((same - 1.0).abs() < 0.001, "expected 1:1, got {same:.2}");
    }

    #[test]
    fn all_themes_meet_wcag_aa_text_contrast() {
        for kind in AppThemeKind::ALL {
            let p = ThemePalette::for_kind(kind);
            let checks = [
                ("on_background/background", p.on_background, p.background),
                ("on_background/panel_alt", p.on_background, p.panel_alt),
                ("on_background/selected_bg", p.on_background, p.selected_bg),
                ("on_surface/surface", p.on_surface, p.surface),
                (
                    "on_surface/surface_elevated",
                    p.on_surface,
                    p.surface_elevated,
                ),
                ("on_surface/hover_bg", p.on_surface, p.hover_bg),
                ("on_surface/neutral_bg", p.on_surface, p.neutral_bg),
                ("muted/background", p.muted, p.background),
                ("muted/panel_alt", p.muted, p.panel_alt),
                ("muted/surface", p.muted, p.surface),
                ("muted/surface_elevated", p.muted, p.surface_elevated),
                ("muted/neutral_bg", p.muted, p.neutral_bg),
                ("on_primary/primary", p.on_primary, p.primary),
                ("on_primary/primary_hover", p.on_primary, p.primary_hover),
                ("on_error/danger_fill", p.on_error, p.danger_fill()),
                (
                    "on_error/danger_hover_fill",
                    p.on_error,
                    p.danger_hover_fill(),
                ),
                (
                    "primary_variant/background",
                    p.primary_variant,
                    p.background,
                ),
                ("primary_variant/surface", p.primary_variant, p.surface),
                (
                    "primary_variant/surface_elevated",
                    p.primary_variant,
                    p.surface_elevated,
                ),
                ("success/background", p.success, p.background),
                ("success/surface", p.success, p.surface),
                ("success/success_bg", p.success, p.success_bg),
                ("warning/background", p.warning, p.background),
                ("warning/surface", p.warning, p.surface),
                ("warning/warning_bg", p.warning, p.warning_bg),
                ("error/background", p.error, p.background),
                ("error/surface", p.error, p.surface),
                ("error/surface_elevated", p.error, p.surface_elevated),
                ("error/error_bg", p.error, p.error_bg),
                ("info/background", p.info, p.background),
                ("info/surface", p.info, p.surface),
                ("info/info_bg", p.info, p.info_bg),
            ];
            for (name, fg, bg) in checks {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= WCAG_AA_TEXT,
                    "Theme {:?} pair {name} failed WCAG AA: {ratio:.2}:1 < {WCAG_AA_TEXT}:1 (fg={fg:?}, bg={bg:?})",
                    kind
                );
            }
        }
    }

    #[test]
    fn all_themes_meet_control_boundary_non_text_contrast() {
        const WCAG_NON_TEXT: f32 = 3.0;
        for kind in AppThemeKind::ALL {
            let p = ThemePalette::for_kind(kind);
            let adjacent = [
                ("background", p.background),
                ("panel_alt", p.panel_alt),
                ("surface", p.surface),
                ("surface_elevated", p.surface_elevated),
                ("hover_bg", p.hover_bg),
                ("neutral_bg", p.neutral_bg),
            ];
            for (name, bg) in adjacent {
                let ratio = contrast_ratio(p.control_border, bg);
                assert!(
                    ratio >= WCAG_NON_TEXT,
                    "Theme {:?} control_border/{name} failed WCAG 1.4.11: {ratio:.2}:1 < {WCAG_NON_TEXT}:1",
                    kind
                );
            }
            // Progress bar & segmented part bar fills against neutral_bg track
            for (name, fill) in [
                ("primary_variant", p.primary_variant),
                ("success", p.success),
                ("warning", p.warning),
                ("error", p.error),
                ("info", p.info),
                ("muted", p.muted),
            ] {
                let ratio = contrast_ratio(fill, p.neutral_bg);
                assert!(
                    ratio >= WCAG_NON_TEXT,
                    "Theme {:?} {name}/neutral_bg failed WCAG 1.4.11: {ratio:.2}:1 < {WCAG_NON_TEXT}:1",
                    kind
                );
            }
            // status_badge_button opaque semantic borders against p.surface
            for (name, border) in [
                ("success", p.success),
                ("warning", p.warning),
                ("error", p.error),
                ("info", p.info),
                ("muted", p.muted),
            ] {
                let ratio = contrast_ratio(border, p.surface);
                assert!(
                    ratio >= WCAG_NON_TEXT,
                    "Theme {:?} status_badge_button border {name}/surface failed WCAG 1.4.11: {ratio:.2}:1 < {WCAG_NON_TEXT}:1",
                    kind
                );
            }
            assert_ne!(
                p.primary_hover, p.primary,
                "Theme {:?} needs a distinct primary hover fill",
                kind
            );
            assert_ne!(
                p.control_border, p.border,
                "Theme {:?} keeps decorative border subtle",
                kind
            );
        }
    }

    #[test]
    fn readable_on_picks_aa_text_for_semantic_fills() {
        for kind in AppThemeKind::ALL {
            let p = ThemePalette::for_kind(kind);
            for (name, fill) in [
                ("primary", p.primary),
                ("info", p.info),
                ("success", p.success),
                ("warning", p.warning),
                ("error", p.error),
                ("muted", p.muted),
            ] {
                let fg = p.readable_on(fill);
                let ratio = contrast_ratio(fg, fill);
                assert!(
                    ratio >= WCAG_AA_TEXT,
                    "Theme {:?} readable_on({name}) failed: {ratio:.2}:1",
                    kind
                );
            }
        }
    }

    #[test]
    fn apply_theme_sets_scale_and_comfortable_targets() {
        let ctx = egui::Context::default();
        for kind in AppThemeKind::ALL {
            let p = apply_theme(&ctx, kind);
            let style = ctx.style();
            assert_eq!(style.visuals.dark_mode, !p.is_light);
            assert_eq!(
                style.visuals.interact_cursor,
                Some(egui::CursorIcon::PointingHand)
            );
            assert_eq!(
                style.visuals.widgets.inactive.bg_stroke.color,
                p.control_border
            );
            let control = CornerRadius::same(CONTROL_CORNER_RADIUS);
            let container = CornerRadius::same(CONTAINER_CORNER_RADIUS);
            for w in [
                &style.visuals.widgets.noninteractive,
                &style.visuals.widgets.inactive,
                &style.visuals.widgets.hovered,
                &style.visuals.widgets.active,
                &style.visuals.widgets.open,
            ] {
                assert_eq!(
                    w.corner_radius, control,
                    "theme {kind:?} control corners unified"
                );
            }
            assert_eq!(style.visuals.window_corner_radius, container);
            assert_eq!(style.visuals.menu_corner_radius, container);
            assert!(style.spacing.interact_size.y >= 28.0);
            assert!(!style.interaction.selectable_labels);
            assert!(style.spacing.scroll.floating);
            assert_eq!(style.text_styles[&TextStyle::Heading].size, 18.0);
            assert_eq!(style.text_styles[&TextStyle::Body].size, 13.5);
            assert_eq!(style.text_styles[&TextStyle::Small].size, 11.5);
            assert_eq!(style.text_styles[&TextStyle::Monospace].size, 12.5);
        }
    }

    #[test]
    fn brand_primary_matches_icon_and_meets_contrast_targets() {
        let light = ThemePalette::for_kind(AppThemeKind::Light);
        let brand = Color32::from_rgb(0x14, 0x51, 0x7A);
        assert_eq!(light.primary, brand, "light primary uses the brand color");
        assert_eq!(light.primary_variant, brand);
        assert!(contrast_ratio(light.on_primary, light.primary) >= 7.0);
        assert!(contrast_ratio(light.on_primary, light.primary_hover) >= 7.0);

        let dark = ThemePalette::for_kind(AppThemeKind::Dark);
        assert_eq!(
            dark.background,
            Color32::from_rgb(0x1F, 0x1F, 0x1F),
            "dark canvas uses #1f1f1f"
        );
        assert!(contrast_ratio(dark.on_primary, dark.primary) >= WCAG_AA_TEXT);
        assert!(contrast_ratio(dark.on_primary, dark.primary_hover) >= WCAG_AA_TEXT);
        for (name, surface) in [
            ("background", dark.background),
            ("surface", dark.surface),
            ("surface_elevated", dark.surface_elevated),
            ("hover_bg", dark.hover_bg),
        ] {
            let ratio = contrast_ratio(dark.primary, surface);
            assert!(
                ratio >= 3.0,
                "dark primary/{name} below WCAG 1.4.11 non-text contrast: {ratio:.2}:1"
            );
        }
    }

    #[test]
    fn toggling_theme_keeps_layout_metrics_stable_in_both_style_slots() {
        let ctx = egui::Context::default();

        // Simulate startup in light, then toggling dark -> light like the toolbar button.
        let _ = apply_theme(&ctx, AppThemeKind::Light);
        let dark = apply_theme(&ctx, AppThemeKind::Dark);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        assert_eq!(ctx.style().visuals.panel_fill, dark.background);

        let light = apply_theme(&ctx, AppThemeKind::Light);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        assert_eq!(ctx.style().visuals.panel_fill, light.background);

        for slot in [egui::Theme::Dark, egui::Theme::Light] {
            let style = ctx.style_of(slot);
            assert_eq!(
                style.spacing.button_padding,
                egui::vec2(12.0, 6.0),
                "{slot:?}"
            );
            assert_eq!(style.spacing.item_spacing, egui::vec2(8.0, 6.0), "{slot:?}");
            assert_eq!(
                style.spacing.interact_size,
                egui::vec2(44.0, CONTROL_HEIGHT),
                "{slot:?}"
            );
            assert_eq!(style.spacing.window_margin, Margin::same(14), "{slot:?}");
            assert_eq!(style.text_styles[&TextStyle::Body].size, 13.5, "{slot:?}");
            assert_eq!(style.text_styles[&TextStyle::Button].size, 13.5, "{slot:?}");
        }
        // Custom dark palettes also target the dark slot.
        let obsidian = apply_theme(&ctx, AppThemeKind::Obsidian);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        assert_eq!(ctx.style().visuals.panel_fill, obsidian.background);
    }
}
