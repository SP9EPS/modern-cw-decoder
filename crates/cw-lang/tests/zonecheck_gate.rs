#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T10.4 criterion 2 (fixed before the implementation): 1000 generated
//! contest QSOs with zones from `cty.dat`: 0 false warnings; one zone per QSO replaced by a zone
//! outside the country: ≥ 95% flagged; callers with `/`: 0 warnings.

use cw_core::rng::Rng;
use cw_lang::cty::CtyTable;
use cw_lang::valid_call;
use cw_lang::zonecheck::ZoneChecker;
use std::path::PathBuf;
use std::sync::Arc;

fn table() -> Arc<CtyTable> {
    let p = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../databases/cty.dat"
    ));
    Arc::new(CtyTable::load(&p).unwrap())
}

/// A callsign of a random entity whose primary prefix is plain letters/digits, and its zones.
fn call(t: &CtyTable, rng: &mut Rng) -> (String, Vec<u8>) {
    loop {
        let e = &t.entities[rng.int_range(0, t.entities.len() as i64) as usize];
        let p = e.prefix.trim_start_matches('*');
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let mut c = p.to_string();
        if !c.ends_with(|ch: char| ch.is_ascii_digit()) {
            c.push(char::from(b'0' + rng.int_range(0, 10) as u8));
        }
        for _ in 0..rng.int_range(2, 4) {
            c.push(char::from(b'A' + rng.int_range(0, 26) as u8));
        }
        if !valid_call(&c) {
            continue;
        }
        match t.lookup(&c) {
            Some(m) if m.entity.name == e.name => return (c, m.entity.zones.clone()),
            _ => continue,
        }
    }
}

fn pick(z: &[u8], rng: &mut Rng) -> u8 {
    z[rng.int_range(0, z.len() as i64) as usize]
}

fn outside(z: &[u8], rng: &mut Rng) -> u8 {
    loop {
        let v = rng.int_range(1, 41) as u8;
        if !z.contains(&v) {
            return v;
        }
    }
}

fn fmt_zone(z: u8, rng: &mut Rng) -> String {
    let s = format!("{z:02}");
    if rng.bool(0.3) {
        s.replace('0', "T")
    } else {
        s
    }
}

/// Runs `n` QSOs; `corrupt`: replace the CQ station's or the caller's zone; `portable`: callers
/// sign `/P`. Returns (warnings, corrupted zones flagged, corrupted zones, warnings on the
/// caller's exchange).
fn run(n: usize, corrupt: bool, portable: bool) -> (usize, usize, usize, usize) {
    let t = table();
    let mut rng = Rng::from_seed(20_261_121);
    let mut ch = ZoneChecker::new(Arc::clone(&t));
    let (mut warnings, mut flagged, mut bad, mut on_caller) = (0, 0, 0, 0);
    let mut time = 0.0;
    let (mut a, mut za) = call(&t, &mut rng);
    for q in 0..n {
        if q % 10 == 0 {
            (a, za) = call(&t, &mut rng); // a new CQ station every 10 QSOs
        }
        let (b0, zb) = call(&t, &mut rng);
        let b = if portable { format!("{b0}/P") } else { b0 };
        let which = rng.bool(0.5); // true: corrupt A's zone
        let za_sent = if corrupt && which {
            outside(&za, &mut rng)
        } else {
            pick(&za, &mut rng)
        };
        let zb_sent = if corrupt && !which {
            outside(&zb, &mut rng)
        } else {
            pick(&zb, &mut rng)
        };
        let (sa, sb) = (fmt_zone(za_sent, &mut rng), fmt_zone(zb_sent, &mut rng));
        let reply = match rng.int_range(0, 4) {
            0 => format!("TU 5NN {sb}"),
            1 => format!("R 5NN {sb}"),
            2 => format!("5NN {sb}"),
            _ => format!("{a} 5NN {sb}"),
        };
        let mut w_a = 0;
        let mut w_b = 0;
        for (k, (text, is_a)) in [
            (format!("CQ TEST {a} {a} TEST"), false),
            (b.clone(), false),
            (format!("{b} 5NN {sa}"), true),
            (reply, false),
            (format!("TU {a} TEST"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let w = ch.check(&text, time + 2.0 * k as f64);
            warnings += w.len();
            if is_a {
                w_a += w.len();
            } else if k == 3 {
                w_b += w.len();
            }
        }
        on_caller += w_b;
        if corrupt {
            bad += 1;
            if (which && w_a > 0) || (!which && w_b > 0) {
                flagged += 1;
            }
        }
        time += 20.0;
    }
    (warnings, flagged, bad, on_caller)
}

#[test]
fn no_false_warnings_on_1000_correct_qsos() {
    let (w, _, _, _) = run(1000, false, false);
    assert_eq!(w, 0, "false warnings");
}

#[test]
fn at_least_95_percent_of_wrong_zones_are_flagged() {
    let (w, flagged, bad, _) = run(1000, true, false);
    eprintln!("flagged {flagged}/{bad}, warnings {w}");
    assert_eq!(bad, 1000);
    assert!(flagged * 100 >= 95 * bad, "{flagged}/{bad}");
    assert_eq!(w, flagged, "no warning on the zone that was not changed");
}

#[test]
fn portable_callers_get_no_warnings() {
    // the /P callers' zones are never checked (even when wrong); the CQ station's still are
    let (w, flagged, _, on_caller) = run(1000, true, true);
    assert_eq!(on_caller, 0, "warnings on /P callers");
    assert_eq!(w, flagged, "only the CQ station's wrong zones");
    assert!(
        flagged > 400,
        "{flagged}: about half the QSOs have the CQ station's zone wrong"
    );
    let (w_ok, _, _, _) = run(1000, false, true);
    assert_eq!(w_ok, 0);
}
