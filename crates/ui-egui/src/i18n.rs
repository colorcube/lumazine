//! Bilingual DE/EN UI helper synchronized with `lumaprint_i18n::Language`.

use lumaprint_i18n::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLang {
    #[default]
    De,
    En,
}

impl UiLang {
    pub fn from_env() -> Self {
        match Language::from_env() {
            Language::German => Self::De,
            Language::English => Self::En,
        }
    }

    pub fn apply_global(self) {
        let lp_lang = match self {
            Self::De => Language::German,
            Self::En => Language::English,
        };
        lumaprint_i18n::set_language(lp_lang);
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::De => "Deutsch",
            Self::En => "English",
        }
    }

    pub fn t<'a>(self, de: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::De => de,
            Self::En => en,
        }
    }
}
