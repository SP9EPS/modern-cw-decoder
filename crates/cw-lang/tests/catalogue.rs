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
            "cqwpx-rtty",
            "arrl-10m",
            "arrl-160m",
            "wae-cw",
            "wae-rtty",
            "wag",
            "darc-10m",
            "darc-xmas",
            "darc-easter",
            "darc-rtty-short",
            "dtc",
            "agcw-hny",
            "agcw-yl",
            "uba-dx-cw",
            "uba-on-cw",
            "rsgb-iota",
            "rsgb-low-power",
            "rsgb-afs-cw",
            "king-of-spain-cw",
            "ea-rtty",
            "jidx-cw",
            "okomdx-cw",
            "sac-cw",
            "oceania-cw",
            "ha-dx",
            "lz-dx",
            "ukei-dx-cw",
            "yo-dx",
            "9a-dx",
            "stew-perry",
            "bartg-hf-rtty",
            "cq160-cw",
            "tisza-cup",
            "wwsa-cw",
            "marconi-hf",
            "pro-cw",
            "naqcc-sprint",
            "skcc-wes",
            "skcc-sks",
            "skcc-skse",
            "sartg-ny",
            "sartg-ww",
            "spdx-rtty",
            "xe-rtty",
            "ig-ry-rtty",
            "pacc",
            "eudx",
            "ww-pmc",
            "sa10m",
            "un-dx",
            "smmc",
            "portugal-day",
            "rac-canada-day",
            "yota",
            "euhfc",
            "rda",
            "trc-dx",
            "ntc-qso-party",
            "eucw-160",
            "dig-qso-party-cw",
            "vfdb-cw",
            "international-naval",
            "mi-qrp-sprint",
            "agcw-qrp",
            "agcw-qrp-party",
            "eucw-qrs",
            "vermont-qp",
            "missouri-qp",
            "ontario-qp",
            "salmon-run",
            "texas-qp",
            "arizona-qp",
            "illinois-qp",
            "scry-rtty",
            "trc-digi-rtty",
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

#[test]
fn the_entries_read_on_2026_12_23_accept_the_examples_of_their_rules() {
    let c = catalogue();
    // (id, words the rules name as the field after the report, words that are none)
    let want: [(&str, &[&str], &[&str]); 50] = [
        (
            "arrl-10m",
            &["CT", "AK", "HI", "CMX", "LB", "1256"],
            &["EMA", "R1"],
        ),
        (
            "arrl-160m",
            &["CT", "EMA", "PAC", "GH", "TER"],
            &["MA", "TU"],
        ),
        ("wae-cw", &["001", "431"], &["G01"]),
        ("wae-rtty", &["001"], &["G01"]),
        ("darc-10m", &["001"], &["G01"]),
        ("uba-dx-cw", &["001", "ACC", "XXX", "UBA"], &["ABC"]),
        ("uba-on-cw", &["001", "MCL"], &["ABC"]),
        ("rsgb-iota", &["254"], &["EU115"]),
        ("rsgb-low-power", &["12"], &["1W5"]),
        ("king-of-spain-cw", &["MU", "C", "SMR", "128"], &["XX"]),
        ("ea-rtty", &["MU", "HQ", "001"], &["XX"]),
        ("jidx-cw", &["01", "50", "24"], &["JA"]),
        ("okomdx-cw", &["APA", "GBM", "ZIL", "001"], &["XYZ"]),
        ("sac-cw", &["001", "1000"], &["OH"]),
        ("oceania-cw", &["001"], &["VK"]),
        ("ha-dx", &["BP", "SZ", "001"], &["XX"]),
        ("lz-dx", &["28", "SF", "VN"], &["91", "XX"]),
        ("ukei-dx-cw", &["001", "OX", "ZE"], &["XX"]),
        ("yo-dx", &["BU", "CJ", "001"], &["XX"]),
        ("9a-dx", &["28", "ZG", "ST"], &["91", "XX"]),
        ("agcw-hny", &["067"], &["067/2583"]),
        ("cq160-cw", &["MA", "ON", "14"], &["41", "XX"]),
        ("tisza-cup", &["15"], &["41"]),
        ("wwsa-cw", &["13"], &["41"]),
        ("marconi-hf", &["001"], &["XX"]),
        ("pro-cw", &["001"], &["XX"]),
        ("sartg-ny", &["001"], &["XX"]),
        ("sartg-ww", &["001"], &["XX"]),
        ("ig-ry-rtty", &["1990"], &["XX"]),
        ("pacc", &["DR", "ZL", "001"], &["XX"]),
        ("eudx", &["AT01", "PL16", "28"], &["AT99", "91"]),
        ("ww-pmc", &["15", "WAR", "ABI"], &["41", "XXX"]),
        ("sa10m", &["13"], &["41"]),
        ("un-dx", &["L17", "001"], &["XX", "L99"]),
        ("smmc", &["28"], &["91"]),
        ("portugal-day", &["LX", "PTS", "001"], &["XX"]),
        ("rac-canada-day", &["ON", "YT", "001"], &["CA"]),
        ("yota", &["18", "25"], &["XX"]),
        ("euhfc", &["82", "05", "00", "TT"], &["1982"]),
        ("trc-dx", &["001"], &["TRC"]),
        ("dig-qso-party-cw", &["1234"], &["DIG"]),
        ("agcw-qrp", &["003"], &["QRP"]),
        ("vermont-qp", &["CHI", "WNS", "WA", "ON"], &["DL"]),
        ("missouri-qp", &["ADR", "HTL", "HLT", "HI"], &["DL"]),
        ("ontario-qp", &["TOR", "NY", "QC"], &["DL"]),
        ("salmon-run", &["KING", "ADA", "OR", "BC"], &["DL"]),
        ("arizona-qp", &["MCP", "TX", "AB"], &["DL"]),
        ("illinois-qp", &["COOK", "LEE", "DC"], &["DL"]),
        ("scry-rtty", &["1994"], &["XX"]),
        ("trc-digi-rtty", &["001"], &["TRC"]),
    ];
    for (id, yes, no) in want {
        let f = &c.get(id).unwrap().exchange;
        for w in yes {
            assert!(f.field_matches(w), "{id}: {w}");
        }
        for w in no {
            assert!(!f.field_matches(w), "{id}: {w}");
        }
    }
    // without a list of the codes the first word after the report is the field
    for id in [
        "wag",
        "darc-xmas",
        "darc-easter",
        "darc-rtty-short",
        "dtc",
        "stew-perry",
        "bartg-hf-rtty",
        "rda",
        "ntc-qso-party",
        "eucw-160",
        "vfdb-cw",
        "international-naval",
        "mi-qrp-sprint",
        "eucw-qrs",
        "agcw-qrp-party",
        "texas-qp",
        "naqcc-sprint",
        "skcc-wes",
        "skcc-sks",
        "skcc-skse",
        "spdx-rtty",
        "xe-rtty",
    ] {
        assert_eq!(c.get(id).unwrap().exchange, ExchangeFormat::RstAny, "{id}");
    }
    // the section or district is a second field next to the serial number
    for (id, w) in [
        ("uba-dx-cw", "ACC"),
        ("uba-on-cw", "MCL"),
        ("ukei-dx-cw", "OX"),
    ] {
        let f = &c.get(id).unwrap().exchange;
        assert!(f.is_second_field(w) && !f.is_second_field("001"), "{id}");
    }
}

#[test]
fn a_decoder_rule_is_named_only_where_the_rules_state_it() {
    let c = catalogue();
    let stated = [
        ("arrl-10m", RuleKind::MultiForbidden),
        ("arrl-160m", RuleKind::MultiForbidden),
        ("sac-cw", RuleKind::AllowedNoClassic),
        ("lz-dx", RuleKind::AllowedAll),
        ("bartg-hf-rtty", RuleKind::AllowedAll),
        ("cq160-cw", RuleKind::Assisted),
        ("tisza-cup", RuleKind::AllowedAll),
        ("sartg-ny", RuleKind::AllowedAll),
        ("sartg-ww", RuleKind::AllowedAll),
        ("pacc", RuleKind::AllowedAll),
        ("eudx", RuleKind::AllowedAll),
        ("ww-pmc", RuleKind::AllowedAll),
        ("sa10m", RuleKind::AllowedAll),
        ("yota", RuleKind::AllowedAll),
        ("euhfc", RuleKind::AllowedAll),
        ("agcw-qrp", RuleKind::Forbidden),
        ("agcw-qrp-party", RuleKind::Forbidden),
        ("eucw-qrs", RuleKind::Forbidden),
        ("smmc", RuleKind::Forbidden),
        ("scry-rtty", RuleKind::AllowedNoClassic),
    ];
    for e in c
        .entries
        .iter()
        .filter(|e| e.verified.as_deref() == Some("2026-12-23"))
    {
        match stated.iter().find(|(id, _)| *id == e.id) {
            Some((_, k)) => assert_eq!(e.rule_text(), RuleText::Kind(*k), "{}", e.id),
            None => assert_eq!(e.rule_text(), RuleText::Unknown, "{}", e.id),
        }
    }
}
