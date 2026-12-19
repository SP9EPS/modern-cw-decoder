#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Property tests for cw-core (Q2): seeds 0..N, failures report the seed.

use cw_core::morse::{pattern, token_for_pattern};
use cw_core::rng::Rng;
use cw_core::score::edit_distance;
use cw_core::token::{decode, encode, SPACE};

const N: u64 = 2000;

fn random_tokens(rng: &mut Rng, max_len: i64, with_space: bool) -> Vec<u8> {
    let len = rng.int_range(0, max_len + 1);
    let mut v = Vec::new();
    for _ in 0..len {
        if with_space && !v.is_empty() && v.last() != Some(&SPACE) && rng.bool(0.15) {
            v.push(SPACE);
        } else {
            v.push(rng.int_range(2, 49) as u8);
        }
    }
    if v.last() == Some(&SPACE) {
        v.pop();
    }
    v
}

#[test]
fn encode_decode_roundtrip() {
    for seed in 0..N {
        let mut rng = Rng::from_seed(seed);
        let mut t = random_tokens(&mut rng, 40, true);
        if t.is_empty() {
            t.push(2);
        }
        let text = decode(&t);
        assert_eq!(encode(&text).unwrap(), t, "seed {seed}: {text:?}");
    }
}

#[test]
fn edit_distance_laws() {
    for seed in 0..N {
        let mut rng = Rng::from_seed(seed);
        let a = random_tokens(&mut rng, 12, true);
        let b = random_tokens(&mut rng, 12, true);
        let c = random_tokens(&mut rng, 12, true);
        let d = |x: &[u8], y: &[u8]| edit_distance(x, y);
        assert_eq!(d(&a, &a), 0, "seed {seed}");
        assert_eq!(d(&a, &b), d(&b, &a), "seed {seed}");
        assert!(d(&a, &c) <= d(&a, &b) + d(&b, &c), "seed {seed}");
        assert!(d(&a, &b) <= a.len().max(b.len()), "seed {seed}");
        assert!(d(&a, &b) >= a.len().abs_diff(b.len()), "seed {seed}");
    }
}

#[test]
fn every_pattern_decodes_to_its_token() {
    for id in 2..=48u8 {
        let p = pattern(id).unwrap();
        assert_eq!(token_for_pattern(p), Some(id), "token {id}");
    }
}
