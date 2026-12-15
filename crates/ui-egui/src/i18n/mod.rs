//! UI translation for LumaZine, built like LumaPrint's `lumaprint-i18n`: source texts are
//! English, [`de::DE`] holds the German translations, and the process-wide language is
//! `lumaprint_i18n`'s (so texts from the shared LumaPrint crates follow the same setting).
//!
//! `tr!("Text")` returns the text in the current language; `tr!("{n} pages", n = 12)`
//! additionally fills named placeholders.

mod de;

use lumaprint_i18n::Language;
use std::collections::HashMap;
use std::sync::OnceLock;

fn german() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| de::DE.iter().copied().collect())
}

/// `english` in the current language (English if no translation exists).
pub fn translate(english: &'static str) -> &'static str {
    match lumaprint_i18n::language() {
        Language::English => english,
        Language::German => german().get(english).copied().unwrap_or(english),
    }
}

macro_rules! tr {
    ($en:literal) => {
        $crate::i18n::translate($en)
    };
    ($en:literal, $($name:ident = $value:expr),+ $(,)?) => {
        lumaprint_i18n::fill(
            $crate::i18n::translate($en),
            &[$((stringify!($name), ($value).to_string())),+],
        )
    };
}
pub(crate) use tr;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `tr!("…")` literal in this crate has a German translation, and the table holds
    /// no stale or duplicate entries.
    #[test]
    fn every_ui_text_has_a_german_translation() {
        let src = include_str!("../lib.rs");
        let mut used = std::collections::BTreeSet::new();
        let mut rest = src;
        while let Some(pos) = rest.find("tr!(") {
            rest = &rest[pos + 4..];
            let trimmed = rest.trim_start();
            let Some(body) = trimmed.strip_prefix('"') else {
                continue;
            };
            let mut end = None;
            let mut escaped = false;
            for (i, ch) in body.char_indices() {
                match ch {
                    '\\' if !escaped => escaped = true,
                    '"' if !escaped => {
                        end = Some(i);
                        break;
                    }
                    _ => escaped = false,
                }
            }
            if let Some(end) = end {
                used.insert(body[..end].replace("\\n", "\n").replace("\\\"", "\""));
            }
        }
        assert!(used.len() > 150, "found only {} tr! texts", used.len());

        let mut keys = std::collections::BTreeSet::new();
        for (en, _) in de::DE {
            assert!(keys.insert(*en), "duplicate German entry: {en:?}");
        }
        let missing: Vec<_> = used.iter().filter(|t| !keys.contains(t.as_str())).collect();
        assert!(
            missing.is_empty(),
            "missing German translations: {missing:#?}"
        );
        let stale: Vec<_> = keys.iter().filter(|k| !used.contains(**k)).collect();
        assert!(stale.is_empty(), "unused German translations: {stale:#?}");
    }

    #[test]
    fn tr_follows_the_shared_language_setting() {
        lumaprint_i18n::set_language(Language::German);
        assert_eq!(translate("Sheet"), "Blatt");
        assert_eq!(
            tr!(
                "{sheet_count} sheets ({side_count} printed sides):",
                sheet_count = 3,
                side_count = 6
            ),
            "3 Blätter (6 Druckseiten):"
        );
        lumaprint_i18n::set_language(Language::English);
        assert_eq!(translate("Sheet"), "Sheet");
    }
}
