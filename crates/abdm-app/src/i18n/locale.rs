use super::{en::EN, zh_cn::ZH_CN, Strings};

/// Concrete resolved UI locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Locale {
    #[default]
    En,
    ZhCn,
}

impl Locale {
    #[allow(dead_code)]
    pub const ALL: [Locale; 2] = [Locale::En, Locale::ZhCn];

    /// BCP-47 locale tag (`"en"` or `"zh-CN"`).
    #[allow(dead_code)]
    pub const fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
        }
    }

    /// Endonym shown in language selectors regardless of active locale.
    pub const fn native_name(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::ZhCn => "简体中文",
        }
    }

    /// Short compact badge label for toolbar switcher buttons.
    pub const fn short_label(self) -> &'static str {
        match self {
            Locale::En => "EN",
            Locale::ZhCn => "中",
        }
    }

    /// Returns the static string catalog for this locale.
    pub const fn strings(self) -> &'static Strings {
        match self {
            Locale::En => &EN,
            Locale::ZhCn => &ZH_CN,
        }
    }

    /// Returns the other supported locale (for one-click toolbar toggle).
    pub const fn toggled(self) -> Self {
        match self {
            Locale::En => Locale::ZhCn,
            Locale::ZhCn => Locale::En,
        }
    }
}

/// User-facing language preference persisted in `AppSettings.language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LanguagePref {
    #[default]
    System,
    En,
    ZhCn,
}

impl LanguagePref {
    pub const ALL: [LanguagePref; 3] = [LanguagePref::System, LanguagePref::En, LanguagePref::ZhCn];

    /// Stable serialized identifier (`"system"`, `"en"`, `"zh-CN"`).
    #[allow(dead_code)]
    pub const fn id(self) -> &'static str {
        match self {
            LanguagePref::System => "system",
            LanguagePref::En => "en",
            LanguagePref::ZhCn => "zh-CN",
        }
    }

    /// Parse from `AppSettings.language` (`None`, `"system"`, `"en"`, `"zh-CN"`, etc.).
    pub fn from_option(value: Option<&str>) -> Self {
        let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
            return LanguagePref::System;
        };
        let normalized = raw.to_ascii_lowercase().replace('_', "-");
        match normalized.as_str() {
            "system" | "auto" => LanguagePref::System,
            "zh" | "zh-cn" | "zh-hans" | "zh-sg" => LanguagePref::ZhCn,
            s if s.starts_with("zh-hans-") => LanguagePref::ZhCn,
            "en" => LanguagePref::En,
            s if s.starts_with("en-") => LanguagePref::En,
            _ => LanguagePref::System,
        }
    }

    /// Convert to `AppSettings.language` (`None` means follow system locale).
    pub fn to_option(self) -> Option<String> {
        match self {
            LanguagePref::System => None,
            LanguagePref::En => Some("en".to_string()),
            LanguagePref::ZhCn => Some("zh-CN".to_string()),
        }
    }

    /// Resolve this preference against an optional OS BCP-47 locale tag.
    pub fn resolve(self, system_locale: Option<&str>) -> Locale {
        match self {
            LanguagePref::En => Locale::En,
            LanguagePref::ZhCn => Locale::ZhCn,
            LanguagePref::System => resolve_system_locale(system_locale),
        }
    }

    /// Display label in the active UI locale (System uses localized text; concrete locales use endonyms).
    pub fn label(self, strings: &Strings) -> &str {
        match self {
            LanguagePref::System => strings.common.lang_system,
            LanguagePref::En => Locale::En.native_name(),
            LanguagePref::ZhCn => Locale::ZhCn.native_name(),
        }
    }
}

fn resolve_system_locale(system_locale: Option<&str>) -> Locale {
    let Some(raw) = system_locale.map(str::trim).filter(|s| !s.is_empty()) else {
        return Locale::En;
    };
    let normalized = raw.to_ascii_lowercase().replace('_', "-");
    if normalized == "zh"
        || normalized == "zh-cn"
        || normalized == "zh-sg"
        || normalized == "zh-hans"
        || normalized.starts_with("zh-hans-")
        || normalized.starts_with("zh-cn-")
        || normalized.starts_with("zh-sg-")
    {
        Locale::ZhCn
    } else {
        Locale::En
    }
}
