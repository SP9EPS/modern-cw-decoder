//! The login automaton: ordinary logins, hostile input and chunking.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use cw_spots::{Action, Login, Reason, MAX_ATTEMPTS, MAX_LINE, PROMPT, WELCOME};

fn feed(l: &mut Login, s: &[u8]) -> Vec<Action> {
    l.feed(s)
}

fn logged(call: &str) -> Vec<Action> {
    vec![Action::LoggedIn(call.into()), Action::Send(WELCOME)]
}

#[test]
fn a_call_with_crlf_logs_in_and_gets_the_welcome() {
    let mut l = Login::new();
    assert_eq!(feed(&mut l, b"sp0xxx\r\n"), logged("SP0XXX"));
    assert!(l.is_logged_in() && !l.is_closed());
}

#[test]
fn every_line_ending_ends_exactly_one_line() {
    for end in [&b"\r\n"[..], b"\n", b"\r", b"\r\0"] {
        let mut l = Login::new();
        let mut input = b"W1AW".to_vec();
        input.extend_from_slice(end);
        assert_eq!(feed(&mut l, &input), logged("W1AW"), "{end:?}");
        // The next line is a command, not a second login or an empty line.
        let mut more = b"sh/dx".to_vec();
        more.extend_from_slice(end);
        assert_eq!(feed(&mut l, &more), vec![Action::Command], "{end:?}");
    }
}

#[test]
fn input_split_into_single_bytes_gives_the_same_result() {
    let mut l = Login::new();
    let mut got = Vec::new();
    for b in b"N1MM-2\r\nset/dx\r\n" {
        got.extend(feed(&mut l, &[*b]));
    }
    let mut want = logged("N1MM-2");
    want.push(Action::Command);
    assert_eq!(got, want);
}

#[test]
fn many_lines_in_one_read_are_handled_in_order() {
    let mut l = Login::new();
    let got = feed(&mut l, b"\r\nW1AW\r\nsh/dx\r\nsh/wwv\r\nset/x\r\n");
    let mut want = vec![Action::Send(PROMPT)];
    want.extend(logged("W1AW"));
    want.extend(std::iter::repeat_n(Action::Command, 3));
    assert_eq!(got, want);
}

#[test]
fn bad_logins_get_the_prompt_again_and_then_the_door() {
    let mut l = Login::new();
    assert_eq!(feed(&mut l, b"\r\n"), vec![Action::Send(PROMPT)]);
    assert_eq!(feed(&mut l, b"two words\r\n"), vec![Action::Send(PROMPT)]);
    assert_eq!(MAX_ATTEMPTS, 3);
    assert_eq!(
        feed(&mut l, b"\x01\x02\r\n"),
        vec![Action::Disconnect(Reason::TooManyAttempts)]
    );
    assert!(l.is_closed());
    assert!(feed(&mut l, b"W1AW\r\n").is_empty());
    assert!(!l.is_logged_in());
}

#[test]
fn a_good_login_after_a_bad_one_works() {
    let mut l = Login::new();
    assert_eq!(feed(&mut l, b"\r\n"), vec![Action::Send(PROMPT)]);
    assert_eq!(feed(&mut l, b"W1AW\r\n"), logged("W1AW"));
}

#[test]
fn too_long_calls_control_bytes_and_non_utf8_are_refused() {
    for bad in [
        &b"ABCDEFGHIJKLMNOP"[..],
        b"W1\x00AW",
        b"W1\x1bAW",
        b"W1\tAW",
        b"\xff\xfe",
        b"W1A\xc3",
        b"\xc0\x80",
        "ŁÓDŹ".as_bytes(),
        b"W1AW;rm",
        b"GET / HTTP/1.1",
    ] {
        let mut l = Login::new();
        let mut input = bad.to_vec();
        input.extend_from_slice(b"\r\n");
        // 0xff starts a telnet command and swallows bytes, so only check that nothing logs in.
        let got = feed(&mut l, &input);
        assert!(
            !got.iter().any(|a| matches!(a, Action::LoggedIn(_))),
            "{bad:?}: {got:?}"
        );
        assert!(!l.is_logged_in());
    }
}

#[test]
fn fifteen_characters_pass_and_spaces_around_are_trimmed() {
    let mut l = Login::new();
    assert_eq!(
        feed(&mut l, b"  VP8/G3ABCDE-12 \t\r\n"),
        logged("VP8/G3ABCDE-12")
    );
}

#[test]
fn a_line_over_the_limit_without_end_is_dropped_up_to_its_end() {
    let mut l = Login::new();
    let long = vec![b'A'; MAX_LINE * 40];
    assert!(feed(&mut l, &long).is_empty());
    assert!(feed(&mut l, &long).is_empty());
    // The end of the long line is one refused attempt, even though a valid-looking tail follows.
    assert_eq!(feed(&mut l, b"W1AW\r\n"), vec![Action::Send(PROMPT)]);
    assert_eq!(feed(&mut l, b"W1AW\r\n"), logged("W1AW"));
}

#[test]
fn a_line_of_exactly_the_limit_is_still_a_line_but_one_more_byte_is_not() {
    let mut l = Login::new();
    let mut ok = vec![b' '; MAX_LINE - 4];
    ok.extend_from_slice(b"W1AW");
    ok.extend_from_slice(b"\r\n");
    assert_eq!(feed(&mut l, &ok), logged("W1AW"));
    let mut l = Login::new();
    let mut over = vec![b' '; MAX_LINE - 3];
    over.extend_from_slice(b"W1AW\r\n");
    assert_eq!(feed(&mut l, &over), vec![Action::Send(PROMPT)]);
}

#[test]
fn telnet_negotiation_is_skipped_not_taken_for_text() {
    let mut l = Login::new();
    let mut input = vec![255, 253, 1, 255, 251, 3]; // IAC DO ECHO, IAC WILL SGA
    input.extend_from_slice(&[255, 250, 24, 0, b'X', b'T', 255, 240]); // IAC SB TTYPE … IAC SE
    input.extend_from_slice(b"W1");
    input.extend_from_slice(&[255, 255]); // IAC IAC: a literal 255, dropped
    input.extend_from_slice(b"AW\r\n");
    assert_eq!(feed(&mut l, &input), logged("W1AW"));
}

#[test]
fn a_subnegotiation_without_its_end_swallows_input_but_stays_bounded() {
    let mut l = Login::new();
    let mut input = vec![255, 250, 24];
    input.extend(std::iter::repeat_n(b'A', 100_000));
    assert!(feed(&mut l, &input).is_empty());
    assert!(!l.is_logged_in());
}

#[test]
fn after_the_login_text_is_counted_never_echoed_or_stored() {
    let mut l = Login::new();
    feed(&mut l, b"W1AW\r\n");
    let got = feed(&mut l, b"set/dx\r\nGET / HTTP/1.1\r\n\x1b[31m\r\n\r\n");
    assert_eq!(
        got,
        std::iter::repeat_n(Action::Command, 4).collect::<Vec<_>>()
    );
    // An over-long command is one ignored line, too.
    let mut long = vec![b'x'; 10 * MAX_LINE];
    long.extend_from_slice(b"\r\n");
    assert_eq!(feed(&mut l, &long), vec![Action::Command]);
}

#[test]
fn deterministic_random_bytes_never_panic_and_only_ever_log_in_with_clean_calls() {
    for (i, chunk) in cw_testkit::hostile::random_bytes(41, 2000, 600)
        .iter()
        .enumerate()
    {
        let mut l = Login::new();
        let mut all = Vec::new();
        for part in chunk.chunks(1 + i % 7) {
            all.extend(feed(&mut l, part));
        }
        for a in all {
            if let Action::LoggedIn(c) = a {
                assert!(!c.is_empty() && c.len() <= 15, "{c:?}");
                assert!(c.bytes().all(|b| b.is_ascii_uppercase()
                    || b.is_ascii_digit()
                    || b == b'/'
                    || b == b'-'));
            }
        }
    }
    for chunk in cw_testkit::hostile::mutations(b"W1AW\r\nsh/dx\r\n", 7, 500) {
        let mut l = Login::new();
        let _ = feed(&mut l, &chunk);
    }
}

#[test]
fn fixed_texts_are_printable_ascii_with_crlf_only_in_the_welcome() {
    assert!(PROMPT.bytes().all(|b| (0x20..0x7f).contains(&b)));
    assert!(WELCOME.ends_with("\r\n"));
    assert!(WELCOME[..WELCOME.len() - 2]
        .bytes()
        .all(|b| (0x20..0x7f).contains(&b)));
}
