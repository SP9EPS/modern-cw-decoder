#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC2.2: the packets captured from a live N1MM (`docs/results/func21-pakiety-n1mm.md`), and the same packets damaged.

use cw_lang::n1mm::{
    parse_datagram, N1mmError, N1mmMessage, SpotAction, SpotStatus, MAX_DATAGRAM, MAX_DEPTH,
    MAX_TAGS, MAX_TEXT,
};
use cw_testkit::hostile;

const SAMPLE: &str = include_str!("../../../testdata/n1mm-udp/n1mm-1.0.11118-dx.jsonl");

fn base64(s: &str) -> Vec<u8> {
    let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for b in s.bytes().filter(|b| *b != b'=') {
        let v = abc.iter().position(|a| *a == b).expect("base64") as u32;
        acc = (acc << 6 | v) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// The datagrams of the sample with the clock of the capture.
fn sample() -> Vec<(String, Vec<u8>)> {
    let read = |l: &str| {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        let raw = base64(v["b64"].as_str().unwrap());
        assert_eq!(raw.len() as u64, v["len"].as_u64().unwrap());
        (v["utc"].as_str().unwrap().to_owned(), raw)
    };
    SAMPLE.lines().map(read).collect()
}

fn messages() -> Vec<(String, N1mmMessage)> {
    let read = |(t, raw): (String, Vec<u8>)| (t, parse_datagram(&raw).unwrap());
    sample().into_iter().map(read).collect()
}

#[test]
fn every_datagram_of_the_sample_is_read() {
    let mut n = [0; 6];
    for (_, m) in messages() {
        n[match m {
            N1mmMessage::Radio(_) => 0,
            N1mmMessage::Contact(_) => 1,
            N1mmMessage::Replace(_) => 2,
            N1mmMessage::Delete(_) => 3,
            N1mmMessage::Spot(_) => 4,
            N1mmMessage::Other => 5,
        }] += 1;
    }
    // 33 others: 29 dynamicresults and 4 lookupinfo
    assert_eq!(n, [39, 3, 1, 1, 8, 33]);
}

#[test]
fn the_radio_follows_the_steps_of_the_operator() {
    let mut khz: Vec<i64> = Vec::new();
    let mut sending = Vec::new();
    let mut run = Vec::new();
    for (t, m) in messages() {
        let N1mmMessage::Radio(r) = m else { continue };
        assert_eq!(
            (r.radio_nr, r.active_radio_nr, r.mode.as_str()),
            (1, 1, "CW")
        );
        assert_eq!(r.my_call.as_deref(), Some("K1TST"));
        assert_eq!(r.station.as_deref(), Some("STATION"));
        assert!(!r.is_split && (r.freq_hz - r.tx_freq_hz).abs() < 1e-6);
        let k = (r.freq_hz / 1000.0).round() as i64;
        if khz.last() != Some(&k) {
            khz.push(k);
        }
        if sending.last().is_none_or(|(_, s)| *s != r.is_transmitting) {
            sending.push((t, r.is_transmitting));
        }
        if run.last() != Some(&r.is_running) {
            run.push(r.is_running);
        }
    }
    assert_eq!(khz, [14092, 14025, 14030, 14028, 7005, 14028]);
    // only F1 was sent; the caption "F3 Tu" stays in later packets, but N1MM was not sending
    let sending: Vec<_> = sending.iter().map(|(t, s)| (t.as_str(), *s)).collect();
    assert_eq!(
        sending,
        [("17:59:48", false), ("18:01:31", true), ("18:01:34", false)]
    );
    assert_eq!(run, [false, true, false, true]);
}

#[test]
fn a_change_and_a_deletion_point_at_their_contacts() {
    let mut log = Vec::new();
    for (_, m) in messages() {
        match m {
            N1mmMessage::Contact(c) => {
                assert_eq!(c.old_call.as_ref(), Some(&c.call));
                assert_eq!(
                    (c.contest.as_deref(), c.mode.as_str(), c.radio_nr),
                    (Some("DX"), "CW", 1)
                );
                assert!((c.rx_freq_hz - 14_028_000.0).abs() < 1e-6);
                log.push(c);
            }
            N1mmMessage::Replace(c) => {
                let old = log
                    .iter_mut()
                    .find(|o| o.id == c.id)
                    .expect("the contact is known");
                assert_eq!(c.old_call.as_ref(), Some(&old.call));
                assert_ne!(c.call, old.call);
                assert_eq!(c.unix_s, old.unix_s);
                *old = c;
            }
            N1mmMessage::Delete(d) => {
                let i = log
                    .iter()
                    .position(|o| o.id == d.id)
                    .expect("the contact is known");
                assert_eq!((&log[i].call, log[i].unix_s), (&d.call, d.unix_s));
                log.remove(i);
            }
            _ => {}
        }
    }
    let calls: Vec<_> = log.iter().map(|c| c.call.as_str()).collect();
    assert_eq!(calls, ["K8TST", "K11TST"]);
    assert_eq!(log[1].unix_s - log[0].unix_s, 15);
}

#[test]
fn spots_come_with_their_worth_and_go() {
    let mut spots = Vec::new();
    for (_, m) in messages() {
        if let N1mmMessage::Spot(s) = m {
            spots.push(((s.freq_hz / 1000.0).round() as i64, s.action));
        }
    }
    let mult = SpotAction::Add(SpotStatus::SingleMult);
    let own_cq = SpotAction::Add(SpotStatus::Cq);
    assert_eq!(
        spots,
        [
            (14255, mult),
            (7260, mult),
            (14028, own_cq),
            (7155, mult),
            (14028, SpotAction::Delete),
            (14028, own_cq),
            (14275, mult),
            (14314, mult),
        ]
    );
}

/// Every text of an accepted message is short and has no control characters.
fn check(m: &N1mmMessage) {
    let ok = |s: &str| {
        assert!(
            !s.is_empty() && s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control),
            "{s:?}"
        )
    };
    let hz = |f: f64| assert!((100_000.0..=60_000_000.0).contains(&f), "{f}");
    match m {
        N1mmMessage::Radio(r) => {
            [&r.station, &r.my_call, &r.op_call]
                .into_iter()
                .flatten()
                .for_each(|s| ok(s));
            ok(&r.mode);
            hz(r.freq_hz);
            hz(r.tx_freq_hz);
        }
        N1mmMessage::Contact(c) | N1mmMessage::Replace(c) => {
            [&c.contest, &c.my_call, &c.old_call]
                .into_iter()
                .flatten()
                .for_each(|s| ok(s));
            [&c.id, &c.call, &c.mode].into_iter().for_each(|s| ok(s));
            hz(c.rx_freq_hz);
        }
        N1mmMessage::Delete(d) => [&d.id, &d.call].into_iter().for_each(|s| ok(s)),
        N1mmMessage::Spot(s) => {
            s.spotter.iter().for_each(|s| ok(s));
            [&s.call, &s.mode].into_iter().for_each(|s| ok(s));
            hz(s.freq_hz);
        }
        N1mmMessage::Other => {}
    }
}

#[test]
fn damaged_packets_give_an_error_or_a_sane_message() {
    let mut kinds = Vec::new();
    for (_, raw) in sample() {
        let kind = std::mem::discriminant(&parse_datagram(&raw).unwrap());
        if kinds.contains(&kind) {
            continue;
        }
        kinds.push(kind);
        let seed = kinds.len() as u64;
        let cases = hostile::all_for(&raw, seed)
            .into_iter()
            .chain(hostile::mutations(&raw, seed + 100, 5000));
        for c in cases {
            if let Ok(m) = parse_datagram(&c) {
                check(&m);
            }
        }
    }
    assert_eq!(kinds.len(), 6);
}

#[test]
fn a_cut_packet_is_never_taken_for_a_whole_one() {
    for (_, raw) in sample() {
        let whole = parse_datagram(&raw).unwrap();
        if whole == N1mmMessage::Other {
            continue;
        }
        let body = raw.trim_ascii_end().len();
        for n in 0..body {
            assert!(parse_datagram(&raw[..n]).is_err(), "{n} of {body}");
        }
    }
}

#[test]
fn the_limits_hold() {
    let spot = |extra: &str| {
        format!(
            "<spot>{extra}<dxcall>K2TST</dxcall><frequency>14025</frequency><timestamp>2026-12-23 18:00:31</timestamp>\
             <action>delete</action><mode>CW</mode></spot>"
        )
    };
    let read = |s: String| parse_datagram(s.as_bytes());
    assert!(read(spot("")).is_ok());

    let long = spot("");
    let pad = MAX_DATAGRAM - long.len();
    assert!(read(long.clone() + &" ".repeat(pad)).is_ok());
    assert_eq!(
        read(long + &" ".repeat(pad + 1)),
        Err(N1mmError::TooLong(MAX_DATAGRAM + 1))
    );

    // the root is the first level, and the spot has 6 tags of its own
    let nest = |n: usize| "<a>".repeat(n) + &"</a>".repeat(n);
    assert!(read(spot(&nest(MAX_DEPTH - 1))).is_ok());
    assert!(matches!(
        read(spot(&nest(MAX_DEPTH))),
        Err(N1mmError::Xml(_))
    ));
    assert!(read(spot(&"<a/>".repeat(MAX_TAGS - 6))).is_ok());
    assert!(matches!(
        read(spot(&"<a/>".repeat(MAX_TAGS - 5))),
        Err(N1mmError::Xml(_))
    ));

    for bad in hostile::invalid_utf8() {
        assert!(parse_datagram(&bad).is_err());
    }
    assert!(parse_datagram(b"").is_err());
}
