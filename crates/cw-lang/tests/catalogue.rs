#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The contest catalogue shipped in `contests/`.

use cw_lang::contest::{Catalogue, ContestMode, DecoderRule, RuleKind, RuleText};
use cw_lang::ExchangeFormat;
use std::path::PathBuf;

fn catalogue() -> Catalogue {
    let p = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contests/contests.json"
    ));
    Catalogue::from_file(&p).unwrap()
}

#[test]
fn the_shipped_catalogue_loads_without_errors_and_is_verified() {
    let c = catalogue();
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    let ids: Vec<&str> = c.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "cqww-cw",
            "cqwpx-cw",
            "arrl-dx-cw",
            "iaru-hf",
            "spdx",
            "aadx-cw",
            "arrl-rtty-ru",
            "cqww-rtty",
            "cqwpx-rtty"
        ]
    );
    for e in &c.entries {
        assert!(e.is_verified(), "{}", e.id);
        assert!(e.source.starts_with("https://"), "{}", e.id);
    }
}

#[test]
fn shipped_exchanges_accept_the_examples_of_their_rules() {
    let c = catalogue();
    let f = |id: &str| -> ExchangeFormat { c.get(id).unwrap().exchange.clone() };
    // examples and lists quoted in the M10 data draft
    assert!(f("cqww-cw").field_matches("05"));
    assert!(f("cqwpx-cw").field_matches("001"));
    for w in ["MA", "DC", "ON", "LB", "100", "KW", "1K"] {
        assert!(f("arrl-dx-cw").field_matches(w), "{w}");
    }
    assert!(
        !f("arrl-dx-cw").field_matches("AK"),
        "Alaska is DX in ARRL DX"
    );
    for w in ["28", "90", "PZK", "ARRL", "IARU", "R1"] {
        assert!(f("iaru-hf").field_matches(w), "{w}");
    }
    for w in ["B", "R", "Z", "001"] {
        assert!(f("spdx").field_matches(w), "{w}");
    }
    assert!(
        !f("spdx").field_matches("X"),
        "not a province and not a (cut) number"
    );
    assert!(f("aadx-cw").field_matches("25") && f("aadx-cw").glued_matches("59925"));
}

#[test]
fn the_six_entries_carry_the_decoder_rules_of_the_owner_table() {
    use DecoderRule::*;
    let c = catalogue();
    let want = [
        (
            "cqww-cw",
            Assisted,
            "https://cqww.com/rules/2026_rules_cqww.pdf",
        ),
        ("cqwpx-cw", Allowed, "https://cqwpx.com/rules/"),
        (
            "arrl-dx-cw",
            SingleOk,
            "https://contests.arrl.org/ContestRules/DX-Rules.pdf",
        ),
        (
            "iaru-hf",
            SingleOk,
            "https://contests.arrl.org/ContestRules/IARU-HF-Rules.pdf",
        ),
        (
            "spdx",
            Allowed,
            "https://spdxcontest.pzk.org.pl/2026/rules.php",
        ),
        (
            "aadx-cw",
            Allowed,
            "https://www.jarl.org/English/4_Library/A-4-3_Contests/aadx_eng.html",
        ),
    ];
    for (id, rule, url) in want {
        let e = c.get(id).unwrap();
        assert_eq!(e.decoder_rule, rule, "{id}");
        assert!(
            e.decoder_rule_source.starts_with(url),
            "{id}: {}",
            e.decoder_rule_source
        );
        assert_eq!(e.decoder_rule_checked(), Some("2026-11-21"), "{id}");
        assert!(
            e.decoder_rule_note.is_empty(),
            "{id}: the catalogue names a kind, it holds no prose"
        );
        assert!(
            !e.decoder_rule_url().contains(';') && !e.decoder_rule_url().contains(' '),
            "{id}: {}",
            e.decoder_rule_url()
        );
    }
    // the kinds the table gives (the window says each in the language of the operator)
    let kinds = [
        ("cqww-cw", RuleKind::Assisted),
        ("cqwpx-cw", RuleKind::AllowedNoClassic),
        ("arrl-dx-cw", RuleKind::MultiForbidden),
        ("iaru-hf", RuleKind::MultiForbidden),
        ("spdx", RuleKind::AllowedAll),
        ("aadx-cw", RuleKind::AllowedAll),
    ];
    for (id, kind) in kinds {
        let e = c.get(id).unwrap();
        assert_eq!(e.decoder_rule_kind, Some(kind), "{id}");
        assert_eq!(e.rule_text(), RuleText::Kind(kind), "{id}");
    }
}

#[test]
fn the_rtty_entries_have_their_mode_exchanges_and_rules_read_on_2026_12_15() {
    let c = catalogue();
    for id in [
        "cqww-cw",
        "cqwpx-cw",
        "arrl-dx-cw",
        "iaru-hf",
        "spdx",
        "aadx-cw",
    ] {
        assert_eq!(c.get(id).unwrap().mode, ContestMode::Cw, "{id}");
    }
    let want = [
        ("arrl-rtty-ru", RuleKind::MultiForbidden),
        ("cqww-rtty", RuleKind::MultiForbidden),
        ("cqwpx-rtty", RuleKind::AllowedNoClassic),
    ];
    for (id, kind) in want {
        let e = c.get(id).unwrap();
        assert_eq!(e.mode, ContestMode::Rtty, "{id}");
        assert_eq!(e.decoder_rule_kind, Some(kind), "{id}");
        assert_eq!(e.verified.as_deref(), Some("2026-12-15"), "{id}");
        assert_eq!(e.decoder_rule_checked(), Some("2026-12-15"), "{id}");
    }
    let f = |id: &str| -> ExchangeFormat { c.get(id).unwrap().exchange.clone() };
    // ARRL RTTY Roundup: W/VE send the state or province, DX the serial number
    for w in ["MA", "ON", "001", "17"] {
        assert!(f("arrl-rtty-ru").field_matches(w), "{w}");
    }
    assert!(!f("arrl-rtty-ru").field_matches("05X"));
    // CQ WW RTTY: the zone, then (W/VE) the QTH; the rules write NWT and PEI
    for w in ["05", "14", "MA", "DC", "NWT", "PEI", "LB", "NF"] {
        assert!(f("cqww-rtty").field_matches(w), "{w}");
    }
    assert!(f("cqww-rtty").has_cq_zone());
    assert!(
        !f("cqww-rtty").field_matches("KL7"),
        "Alaska sends the zone alone"
    );
    // CQ WPX RTTY: the serial number from 001
    assert!(f("cqwpx-rtty").field_matches("001") && !f("cqwpx-rtty").field_matches("MA"));
}
