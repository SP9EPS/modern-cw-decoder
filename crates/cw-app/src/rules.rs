//! What the contest rules say about a CW decoder (T15.21), as texts and colours for the window.
//! Pure functions, so the choices are tested without a window.

use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::contest::{ContestEntry, DecoderRule, RuleKind, RuleText};
use egui::Color32;

/// The text of a kind of rule in the language of the window (it does not name the contest: the name stands in the list the
/// contest was chosen from).
pub fn kind_text(kind: RuleKind) -> String {
    match kind {
        RuleKind::Assisted => txt().rule_assisted,
        RuleKind::MultiForbidden => txt().rule_multi_forbidden,
        RuleKind::AllowedAll => txt().rule_allowed_all,
        RuleKind::AllowedNoClassic => txt().rule_allowed_no_classic,
        RuleKind::Forbidden => txt().rule_forbidden,
    }
    .to_string()
}

/// The sentence shown under the contest's name: the kind of rule in the language of the window (the catalogue holds
/// no prose), the sentence of an old catalogue entry as it is, or the advice to read the rules when nothing is known.
pub fn rule_text(e: &ContestEntry) -> String {
    match e.rule_text() {
        RuleText::Kind(k) => kind_text(k),
        RuleText::Prose(p) => p.to_string(),
        RuleText::Unknown => txt().rule_unknown.to_string(),
    }
}

/// The colour of the sentence: `forbidden` is an error, `assisted` warns, `single_ok` is plain text, `allowed` is good,
/// `unknown` is dim.
pub fn rule_color(rule: DecoderRule, theme: &Theme) -> Color32 {
    match rule {
        DecoderRule::Assisted => theme.warn,
        DecoderRule::SingleOk => theme.text,
        DecoderRule::Allowed => theme.ok,
        DecoderRule::Forbidden => theme.error,
        DecoderRule::Unknown => theme.text_dim,
    }
}

/// The small line that always goes with it: when the rules were read, and that they change.
pub fn rule_stamp(e: &ContestEntry) -> String {
    match e.decoder_rule_checked() {
        Some(d) => fill(txt().rule_stamp, &[d]),
        None => txt().rule_stamp_no_date.to_string(),
    }
}

/// The warning for the status bar: the contest does not forbid a single-signal decoder, but the
/// many-signals mode is a multi-channel decoder by its rules, and that mode is on.
pub fn multi_mode_warning(rule: DecoderRule, multi_mode: bool) -> Option<&'static str> {
    (rule == DecoderRule::SingleOk && multi_mode).then_some(txt().rule_multi_warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rule: DecoderRule, note: &str, src: &str) -> ContestEntry {
        ContestEntry {
            mode: cw_lang::contest::ContestMode::Cw,
            id: "x".into(),
            name: "X".into(),
            exchange: cw_lang::ExchangeFormat::RstAny,
            source: "https://x".into(),
            verified: None,
            notes: String::new(),
            decoder_rule: rule,
            decoder_rule_note: note.into(),
            decoder_rule_source: src.into(),
            decoder_rule_kind: None,
            decoder_rule_date: None,
        }
    }

    #[test]
    fn text_follows_the_kind_in_every_language_and_unknown_says_to_read_the_rules() {
        use crate::strings::{with_lang, Lang};
        let mut a = entry(DecoderRule::Assisted, "", "https://r");
        a.name = "CQ WW".into();
        a.decoder_rule_kind = Some(RuleKind::Assisted);
        // the sentence is a text of the window in each language; it does not repeat the name of the contest (L6-U3)
        for lang in Lang::ALL {
            let t = with_lang(lang, || rule_text(&a));
            assert!(!t.contains("CQ WW"), "{lang:?}: {t}");
            assert!(!t.contains("{}"), "{lang:?}: {t}");
            assert!(t.chars().count() > 20, "{lang:?}: {t}");
        }
        assert_eq!(
            with_lang(Lang::En, || rule_text(&a)),
            "A CW decoder is an aid; enter the Assisted category."
        );
        assert!(with_lang(Lang::De, || rule_text(&a)).contains("Kategorie Assisted"));
        // a rule without its sentence or kind is not shown as certain (the old `allowed` also meant "all but Classic")
        let plain = entry(DecoderRule::Allowed, " ", "");
        let u0 = entry(DecoderRule::Unknown, "", "");
        assert_eq!(rule_text(&plain), rule_text(&u0));
        assert_eq!(
            rule_text(&entry(DecoderRule::SingleOk, "", "")),
            rule_text(&u0)
        );
        // an old entry with its own sentence shows it as it is
        let old = entry(DecoderRule::Assisted, "Startuj w Assisted.", "u");
        assert_eq!(rule_text(&old), "Startuj w Assisted.");
        let u = entry(DecoderRule::Unknown, "", "");
        assert_eq!(
            with_lang(Lang::Pl, || rule_text(&u)),
            "Sprawdź w regulaminie, czy dekoder CW zmienia kategorię"
        );
        // the five kinds are five different texts
        let all: std::collections::BTreeSet<String> = [
            RuleKind::Assisted,
            RuleKind::MultiForbidden,
            RuleKind::AllowedAll,
            RuleKind::AllowedNoClassic,
            RuleKind::Forbidden,
        ]
        .into_iter()
        .map(|k| with_lang(Lang::En, || kind_text(k)))
        .collect();
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn the_values_have_their_colours() {
        let t = Theme::dark();
        assert_eq!(rule_color(DecoderRule::Assisted, &t), t.warn);
        assert_eq!(rule_color(DecoderRule::SingleOk, &t), t.text);
        assert_eq!(rule_color(DecoderRule::Allowed, &t), t.ok);
        assert_eq!(rule_color(DecoderRule::Forbidden, &t), t.error);
        assert_eq!(rule_color(DecoderRule::Unknown, &t), t.text_dim);
    }

    #[test]
    fn the_stamp_names_the_date_of_the_check() {
        let a = entry(
            DecoderRule::Assisted,
            "n",
            "https://r; sprawdzono 2026-11-21",
        );
        assert_eq!(
            rule_stamp(&a),
            "Stan na 2026-11-21; regulaminy się zmieniają."
        );
        assert_eq!(
            rule_stamp(&entry(DecoderRule::Unknown, "", "")),
            "Regulaminy się zmieniają."
        );
    }

    #[test]
    fn only_single_ok_with_the_many_signals_mode_warns() {
        let w = multi_mode_warning(DecoderRule::SingleOk, true);
        assert_eq!(
            w,
            Some("tryb wielu sygnałów = dekoder wielokanałowy wg regulaminu")
        );
        assert_eq!(multi_mode_warning(DecoderRule::SingleOk, false), None);
        for r in [
            DecoderRule::Assisted,
            DecoderRule::Allowed,
            DecoderRule::Forbidden,
            DecoderRule::Unknown,
        ] {
            assert_eq!(multi_mode_warning(r, true), None);
        }
    }
}
