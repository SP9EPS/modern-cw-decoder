//! The country file `cty.dat` (AD1C, https://www.country-files.com/cty-dat-format/): callsign →
//! DXCC entity and its CQ zones (T10.4).

use crate::error::LangError;
use std::collections::BTreeMap;
use std::path::Path;

/// One DXCC entity of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct CtyEntity {
    /// Country name.
    pub name: String,
    /// Primary prefix (a leading `*` marks the WAE list, kept as written).
    pub prefix: String,
    /// CQ zone of the record.
    pub cq_zone: u8,
    /// Every CQ zone of the entity: the record's zone and all `(nn)` overrides of its aliases
    ///, sorted.
    pub zones: Vec<u8>,
}

/// The CQ zones of the entities that lie in more than one zone, by the entity's primary prefix (L8-d1). `cty.dat` gives the
/// zone of the record and lists the other zones only as exceptions of single callsigns, so the set read from it lacks the
/// zones that whole call areas have (Canada: VE7 is zone 3, Australia: VK6 and VK8 zone 29, Asiatic Russia: UA0Y zone 23).
/// These zones are added to the entity's set; none is taken away. Source: the CQ zone map of the CQ WW rules (SPEC §13 has no
/// other data for it).
pub const ENTITY_ZONES: &[(&str, &[u8])] = &[
    ("VE", &[1, 2, 3, 4, 5]),
    ("VK", &[29, 30]),
    ("UA9", &[16, 17, 18, 19, 23]),
    ("UA", &[16, 17]),
    ("K", &[3, 4, 5]),
    ("PY", &[11, 12, 13]),
    ("LU", &[13, 14]),
    ("CE", &[12, 14]),
    ("BY", &[23, 24, 27]),
    ("OX", &[5, 40]),
];

/// The parsed country file.
#[derive(Clone, Debug, Default)]
pub struct CtyTable {
    /// Entities in file order.
    pub entities: Vec<CtyEntity>,
    /// Alias prefix → (entity index, CQ zone override).
    prefixes: BTreeMap<String, (usize, Option<u8>)>,
    /// Exact callsign (`=CALL`) → (entity index, CQ zone override).
    exact: BTreeMap<String, (usize, Option<u8>)>,
}

/// A callsign's entity and the zone the file gives for it.
#[derive(Clone, Debug, PartialEq)]
pub struct CtyMatch<'a> {
    /// The entity.
    pub entity: &'a CtyEntity,
    /// CQ zone for this callsign (an override, else the record's zone).
    pub cq_zone: u8,
}

fn zone(s: &str, line: usize) -> Result<u8, LangError> {
    s.trim()
        .parse::<u8>()
        .ok()
        .filter(|z| (1..=40).contains(z))
        .ok_or_else(|| {
            LangError::Invalid(format!("cty.dat line {line}: bad CQ zone '{}'", s.trim()))
        })
}

/// Splits an alias into (callsign or prefix, exact, CQ zone override); other overrides
/// (`[nn]`, `<lat/lon>`, `{cc}`, `~tz~`) are skipped.
fn alias(a: &str, line: usize) -> Result<(String, bool, Option<u8>), LangError> {
    let (exact, a) = match a.strip_prefix('=') {
        Some(r) => (true, r),
        None => (false, a),
    };
    let end = a.find(['(', '[', '<', '{', '~']).unwrap_or(a.len());
    let base = a[..end].to_ascii_uppercase();
    if base.is_empty() || !base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') {
        return Err(LangError::Invalid(format!(
            "cty.dat line {line}: bad alias '{a}'"
        )));
    }
    let cq = match (a.find('('), a.find(')')) {
        (Some(i), Some(j)) if i < j => Some(zone(&a[i + 1..j], line)?),
        (None, None) => None,
        _ => {
            return Err(LangError::Invalid(format!(
                "cty.dat line {line}: unclosed '(' in '{a}'"
            )))
        }
    };
    Ok((base, exact, cq))
}

impl CtyTable {
    /// Parses the text of a `cty.dat` file. A malformed record is an error with its line number.
    /// A callsign or prefix listed twice keeps its first entity (as the format asks).
    pub fn parse(text: &str) -> Result<Self, LangError> {
        let mut t = CtyTable::default();
        let mut cur: Option<usize> = None;
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let l = raw.trim_end_matches('\r');
            if l.trim().is_empty() {
                continue;
            }
            if !l.starts_with([' ', '\t']) {
                if cur.is_some() {
                    return Err(LangError::Invalid(format!(
                        "cty.dat line {line}: new record before ';' ended the previous one"
                    )));
                }
                let f: Vec<&str> = l.split(':').collect();
                if f.len() < 9 {
                    return Err(LangError::Invalid(format!(
                        "cty.dat line {line}: a record has 8 fields ending with ':'"
                    )));
                }
                let cq = zone(f[1], line)?;
                t.entities.push(CtyEntity {
                    name: f[0].trim().to_string(),
                    prefix: f[7].trim().to_string(),
                    cq_zone: cq,
                    zones: vec![cq],
                });
                cur = Some(t.entities.len() - 1);
                continue;
            }
            let Some(e) = cur else {
                return Err(LangError::Invalid(format!(
                    "cty.dat line {line}: aliases before the first record"
                )));
            };
            let body = l.trim();
            let done = body.ends_with(';');
            for a in body.trim_end_matches(';').split(',') {
                let a = a.trim();
                if a.is_empty() {
                    continue;
                }
                let (base, exact, cq) = alias(a, line)?;
                if let Some(z) = cq {
                    t.entities[e].zones.push(z);
                }
                let map = if exact { &mut t.exact } else { &mut t.prefixes };
                map.entry(base).or_insert((e, cq));
            }
            if done {
                let z = &mut t.entities[e].zones;
                z.sort_unstable();
                z.dedup();
                cur = None;
            }
        }
        if cur.is_some() {
            return Err(LangError::Invalid(
                "cty.dat: the last record has no ';'".into(),
            ));
        }
        if t.entities.is_empty() {
            return Err(LangError::Invalid("cty.dat: no records".into()));
        }
        for e in &mut t.entities {
            if let Some((_, extra)) = ENTITY_ZONES.iter().find(|(p, _)| *p == e.prefix) {
                e.zones.extend_from_slice(extra);
                e.zones.sort_unstable();
                e.zones.dedup();
            }
        }
        Ok(t)
    }

    /// Reads and parses a `cty.dat` file.
    pub fn load(path: &Path) -> Result<Self, LangError> {
        let text = cw_core::limits::read_text_capped(path, cw_core::limits::MAX_TEXT_FILE_BYTES)
            .map_err(|e| LangError::Invalid(format!("{}: {e}", path.display())))?;
        Self::parse(&text)
    }

    /// The entity of `call`: an exact callsign first, else the longest matching prefix.
    /// Callsigns with `/` (portable, other country) are not looked up.
    pub fn lookup(&self, call: &str) -> Option<CtyMatch<'_>> {
        let call = call.to_ascii_uppercase();
        if call.is_empty() || call.contains('/') {
            return None;
        }
        let exact = self.exact.get(&call).copied();
        let mut by_prefix: Option<&str> = None;
        let hit = exact.or_else(|| {
            (1..=call.len()).rev().find_map(|n| {
                let p = call.get(..n)?;
                let h = self.prefixes.get(p).copied()?;
                by_prefix = Some(p);
                Some(h)
            })
        })?;
        let entity = self.entities.get(hit.0)?;
        // a prefix that another entity has as its own (`3Y` is an alias of Antarctica, `3Y/b` is Bouvet and `3Y/p` Peter 1; not one of the
        // entity's own family) says
        // nothing about which of them a call belongs to when the file has no entry for the call itself: no country is better than a
        // wrong one (PD-10: `3Y0J` was Antarctica)
        if let Some(p) = by_prefix {
            let own = entity.prefix.trim_start_matches('*');
            // (an alias of the entity's OWN family decides: `E5` is South Cook, whose primary is `E5/s` beside North Cook `E5/n`)
            if own != p
                && own.split('/').next() != Some(p)
                && self.entities.iter().enumerate().any(|(i, e)| {
                    i != hit.0
                        && e.prefix.trim_start_matches('*').split('/').next() == Some(p)
                        // (entities of one CQ zone give the same zone check: `CE9` is Antarctica and an alias of South Shetland)
                        && e.cq_zone != entity.cq_zone
                })
            {
                return None;
            }
        }
        Some(CtyMatch {
            entity,
            cq_zone: hit.1.unwrap_or(entity.cq_zone),
        })
    }

    /// Every CQ zone allowed for `call` (all zones of its entity), if the call is known.
    pub fn allowed_zones(&self, call: &str) -> Option<&[u8]> {
        self.lookup(call).map(|m| m.entity.zones.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = "Poland:                   15:  28:  EU:   52.28:   -18.67:    -1.0:  SP:\r\n    3Z,HF,SN,SO,SP,SQ,SR;\r\nUnited States:            05:  08:  NA:   37.60:    91.87:     5.0:  K:\r\n    AA,K,N,W,=AA0BY(3)[6],\r\n    =W6XX(3),W6Q(4);\r\n";

    #[test]
    fn a_prefix_that_is_another_entitys_own_decides_nothing() {
        // PD-10: `3Y` is an alias of Antarctica and the base of the primary prefixes `3Y/b` (Bouvet) and `3Y/p` (Peter 1)
        let t = CtyTable::parse(
            "Bouvet:                   38:  67:  AF:  -54.42:    -3.38:    -1.0:  3Y/b:\r\n    =3Y/LB5SH;\r\nPeter 1 Island:           12:  72:  SA:  -68.77:    90.58:     4.0:  3Y/p:\r\n    =3Y0X;\r\nAntarctica:               13:  74:  SA:  -90.00:     0.00:     0.0:  CE9:\r\n    3Y[73],ZS7(38)[67];\r\nGreece:                   20:  28:  EU:   39.00:    -22.00:    -2.0:  SV:\r\n    SV;\r\nMount Athos:              20:  28:  EU:   40.15:    -24.33:    -2.0:  SV/a:\r\n    =SV2ATH;\r\n",
        )
        .unwrap();
        assert!(
            t.lookup("3Y0J").is_none(),
            "Bouvet, Peter 1 or Antarctica: not said"
        );
        assert_eq!(
            t.lookup("3Y0X").unwrap().entity.name,
            "Peter 1 Island",
            "an exact entry decides"
        );
        assert_eq!(t.lookup("ZS7ABC").unwrap().entity.name, "Antarctica");
        // the entity whose own prefix it is keeps its calls, whatever else starts with it
        assert_eq!(t.lookup("SV1ABC").unwrap().entity.name, "Greece");
    }

    #[test]
    fn records_aliases_and_overrides() {
        let t = CtyTable::parse(MINI).unwrap();
        assert_eq!(t.entities.len(), 2);
        assert_eq!(t.lookup("SP9ABC").unwrap().entity.name, "Poland");
        assert_eq!(t.allowed_zones("sp9abc"), Some(&[15u8][..]));
        let us = t.lookup("W1AW").unwrap();
        assert_eq!((us.entity.prefix.as_str(), us.cq_zone), ("K", 5));
        assert_eq!(us.entity.zones, vec![3, 4, 5]);
        // exact callsign before prefix, its own zone
        assert_eq!(t.lookup("AA0BY").unwrap().cq_zone, 3);
        assert_eq!(
            t.lookup("AA0BYZ").unwrap().cq_zone,
            5,
            "not exact: prefix AA"
        );
        // longest prefix wins
        assert_eq!(t.lookup("W6QAB").unwrap().cq_zone, 4);
        assert!(t.lookup("DL1XYZ").is_none());
        assert!(t.lookup("SP9ABC/P").is_none() && t.lookup("DL/SP9ABC").is_none());
        assert!(t.lookup("").is_none());
    }

    #[test]
    fn entities_that_lie_in_several_zones_allow_all_of_them() {
        // L8-d1: whole call areas of Canada, Australia and Asiatic Russia
        let t = CtyTable::parse(
            "Canada: 05: 09: NA: 44: 78: 5.0: VE:\n    VE,VA,VY1(1)[2];\nAustralia: 30: 59: OC: -23: -132: -10.0: VK:\n    VK;\nAsiatic Russia: 17: 30: AS: 55: -84: -7.0: UA9:\n    R0,UA0,R0Y(16);\nPoland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP;\n",
        )
        .unwrap();
        for (call, zone) in [
            ("VE7ABC", 3),
            ("VA7XYZ", 3),
            ("VE3ABC", 4),
            ("VY1AA", 1),
            ("VK6ABC", 29),
            ("VK8AA", 29),
            ("VK2ABC", 30),
            ("UA0YAB", 23),
            ("UA0AA", 19),
        ] {
            let a = t.allowed_zones(call).unwrap_or_default();
            assert!(a.contains(&zone), "{call}: {a:?}");
        }
        // an entity of one zone stays one zone, and a zone of another entity is still wrong
        assert_eq!(t.allowed_zones("SP9ABC"), Some(&[15u8][..]));
        assert!(!t.allowed_zones("VE7ABC").unwrap().contains(&15));
        assert!(!t.allowed_zones("VK6ABC").unwrap().contains(&14));
    }

    #[test]
    fn malformed_files_are_errors_with_a_line() {
        for (bad, want) in [
            ("Poland: 99: 28: EU: 1: 1: 1: SP:\n SP;\n", "line 1"),
            ("Poland: 15: 28: EU: 1: 1: 1: SP:\n SP\n", "no ';'"),
            ("Poland: 15: 28: EU: 1: 1: 1: SP:\n S-P;\n", "line 2"),
            ("Poland: 15: 28: EU: 1: 1: 1: SP:\n SP(15;\n", "unclosed"),
            ("  SP;\n", "before the first record"),
            ("Poland: 15: 28\n", "8 fields"),
            ("", "no records"),
        ] {
            let e = CtyTable::parse(bad).unwrap_err().to_string();
            assert!(e.contains(want), "{bad:?}: {e}");
        }
        assert!(CtyTable::load(Path::new("/nonexistent/cty.dat")).is_err());
    }
}
