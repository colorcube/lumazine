//! UI translation for LumaZine through LumaPrint's `lumaprint-i18n`: `tr!` is
//! `lumaprint_i18n::tr!`, the LumaPrint tables translate the texts both apps share, and
//! [`de::DE`] adds the German translations of the texts only LumaZine uses.

mod de;

pub(crate) use lumaprint_i18n::tr;

/// Registers LumaZine's German translations with `lumaprint-i18n` (once, at startup).
pub fn register() {
    lumaprint_i18n::set_app_translations(de::DE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumaprint_i18n::{Language, german_translation_in_lumaprint, tr_literals};
    use std::collections::BTreeSet;

    /// Every `tr!("…")` text in this crate has a German translation, and LumaZine's table
    /// holds no stale entries and none that LumaPrint already translates.
    #[test]
    fn every_ui_text_has_a_german_translation() {
        // The UI and the texts the engine prints on sheets (duplex calibration).
        let used: BTreeSet<String> = tr_literals(include_str!("../lib.rs"))
            .into_iter()
            .chain(tr_literals(include_str!("../../../engine/src/lib.rs")))
            .collect();
        assert!(used.len() > 100, "found only {} tr! texts", used.len());

        let mut keys = BTreeSet::new();
        for (en, _) in de::DE {
            assert!(keys.insert(*en), "duplicate German entry: {en:?}");
        }
        let missing: Vec<_> = used
            .iter()
            .filter(|t| !keys.contains(t.as_str()) && german_translation_in_lumaprint(t).is_none())
            .collect();
        assert!(
            missing.is_empty(),
            "missing German translations: {missing:#?}"
        );
        let stale: Vec<_> = keys.iter().filter(|k| !used.contains(**k)).collect();
        assert!(stale.is_empty(), "unused German translations: {stale:#?}");
        let redundant: Vec<_> = keys
            .iter()
            .filter(|k| german_translation_in_lumaprint(k).is_some())
            .collect();
        assert!(
            redundant.is_empty(),
            "already translated by lumaprint-i18n, remove from LumaZine: {redundant:#?}"
        );
    }

    #[test]
    fn tr_follows_the_shared_language_setting() {
        register();
        lumaprint_i18n::set_language(Language::German);
        assert_eq!(
            tr!(
                "Sheet {sheet}{side} ({left}|{right})",
                sheet = 2,
                side = "V",
                left = 5,
                right = 8
            ),
            "Blatt 2V (5|8)"
        );
        assert_eq!(
            tr!(
                "{sheet_count} sheets ({side_count} printed sides):",
                sheet_count = 3,
                side_count = 6
            ),
            "3 Blätter (6 Druckseiten):"
        );
        lumaprint_i18n::set_language(Language::English);
        assert_eq!(
            tr!(
                "Sheet {sheet}{side} ({left}|{right})",
                sheet = 2,
                side = "F",
                left = 5,
                right = 8
            ),
            "Sheet 2F (5|8)"
        );
    }
}
