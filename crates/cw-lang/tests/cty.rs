#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T10.4 criterion 1: the shipped `databases/cty.dat` (CTY-3637).

use cw_lang::cty::CtyTable;
use std::path::PathBuf;

fn table() -> CtyTable {
    let p = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../databases/cty.dat"
    ));
    CtyTable::load(&p).unwrap()
}

#[test]
fn the_shipped_country_file_gives_the_expected_zones() {
    let t = table();
    assert!(t.entities.len() > 300, "{}", t.entities.len());
    assert_eq!(t.allowed_zones("SP9ABC"), Some(&[15u8][..]));
    let w6 = t.allowed_zones("W6ABC").unwrap();
    for z in [3, 4, 5] {
        assert!(w6.contains(&z), "{w6:?}");
    }
    let ua9 = t.allowed_zones("UA9ABC").unwrap();
    for z in [17, 18] {
        assert!(ua9.contains(&z), "{ua9:?}");
    }
    assert_eq!(t.lookup("UA9ABC").unwrap().entity.name, "Asiatic Russia");
    // an exact callsign of the file is found before its prefix (AA0BY: zone 3 in CTY-3637)
    assert_eq!(t.lookup("AA0BY").unwrap().cq_zone, 3);
    assert_eq!(t.lookup("AA0BZ").unwrap().cq_zone, 5);
    assert!(t.lookup("SP9ABC/P").is_none());
    // PD-10: the file has no entry for 3Y0J and `3Y` is an alias of Antarctica beside the primary prefixes `3Y/b` and `3Y/p`: no
    // country, not Antarctica; the exact entry of Peter 1 and the ordinary Antarctic prefixes still decide
    assert!(t.lookup("3Y0J").is_none());
    assert_eq!(t.lookup("3Y0X").unwrap().entity.name, "Peter 1 Island");
    assert_eq!(t.lookup("ZS7ABC").unwrap().entity.name, "Antarctica");
    // RC5-3: an alias of the entity's OWN family decides (E5 is South Cook beside the primary prefixes `E5/n` and `E5/s`, HK0 San
    // Andres beside Malpelo, CE9 an alias of the Antarctic entities); `5K0A` is San Andres by its own alias
    assert!(t.lookup("E51ABC").is_some(), "E51ABC");
    assert_eq!(
        t.lookup("HK0ABC").unwrap().entity.name,
        "San Andres & Providencia"
    );
    assert!(t.lookup("CE9ABC").is_some(), "CE9ABC");
    assert_eq!(
        t.lookup("5K0A").unwrap().entity.name,
        "San Andres & Providencia"
    );
    assert!(t.allowed_zones("E51ABC").is_some() && t.allowed_zones("HK0ABC").is_some());
    for z in t.entities.iter().flat_map(|e| e.zones.iter()) {
        assert!((1..=40).contains(z));
    }
}

#[test]
fn whole_call_areas_of_the_big_countries_are_allowed_in_the_shipped_file() {
    // L8-d1: VE7 is zone 3, VK6 and VK8 zone 29, UA0Y zone 23; none of them may be flagged
    let t = table();
    for (call, zone) in [
        ("VE7ABC", 3),
        ("VA7XYZ", 3),
        ("VE3ABC", 4),
        ("VE1ABC", 5),
        ("VK6ABC", 29),
        ("VK8ABC", 29),
        ("VK2ABC", 30),
        ("UA0YAB", 23),
        ("UA0AB", 19),
        ("UA9AB", 17),
        ("KH6ABC", 31),
        ("KL7ABC", 1),
        ("W6ABC", 3),
        ("K1ABC", 5),
        ("EA8ABC", 33),
    ] {
        let a = t.allowed_zones(call).unwrap_or_default();
        assert!(a.contains(&zone), "{call}: {a:?}");
    }
    // a wrong zone is still wrong
    assert!(!t.allowed_zones("G3ABC").unwrap().contains(&15));
    assert!(!t.allowed_zones("K1ABC").unwrap().contains(&14));
    assert!(!t.allowed_zones("JA1ABC").unwrap().contains(&15));
}
