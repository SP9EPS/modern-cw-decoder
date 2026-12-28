//! The band of a long run (T67.35): sound for hours, made piece by piece, with other callsigns and texts in every piece. It is for memory and time, not for
//! error rates: no labels come with it, and it is no suite.

use crate::keying::{key_text, Fist};
use crate::noise::{add_awgn, awgn_sigma};
use crate::profile_text::{gen_traffic, Traffic};
use crate::ragchew_open::gen_open_text;
use crate::render::PRIMARY_AMPLITUDE;
use crate::textgen::gen_callsign;
use crate::tx::{render_station, TxParams};
use cw_core::rng::Rng;
use cw_core::token::encode_lossy;

/// What is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoakSound {
    /// Stations that call CQ in a contest and work one caller after the other.
    Contest,
    /// Conversations: two stations take turns on each tone.
    Talk,
    /// The noise of the band alone.
    Noise,
    /// Nothing at all (every sample is 0).
    Silence,
}

/// The tones of `n` stations (Hz): the first one is 600 Hz, the others stand from 280 Hz on, 160 Hz apart, not nearer than 100 Hz to it.
pub fn soak_tones(n: usize) -> Vec<f64> {
    let others = (0..).map(|i| 280.0 + 160.0 * f64::from(i));
    let free = others.filter(|f| (f - 600.0_f64).abs() > 100.0);
    std::iter::once(600.0).chain(free).take(n).collect()
}

/// A station other than the first one stays this long on a tone (s); then another one comes, a little beside it and after a pause.
const STAY_S: f64 = 240.0;
/// The weakest station is this much weaker than the strongest one, so that the second opinion has something to read.
const WEAKEST_DB: f64 = 28.0;
/// Where the stations of one tone stand, one after the other (Hz from the tone of [`soak_tones`]).
const BESIDE_HZ: [f64; 3] = [-40.0, 40.0, 0.0];

/// One tone's overs, each with the pause before it (s): `run` calls, and stations of `calls` (or invented ones) answer.
fn contest_qso(run: &str, calls: &[String], rng: &mut Rng) -> Vec<(f64, String)> {
    let caller = match calls.len() {
        0 => gen_callsign(rng),
        _ => rng.pick(calls).clone(),
    };
    let nr = rng.int_range(1, 999);
    vec![
        (rng.range(1.5, 4.0), format!("CQ TEST {run} {run} TEST")),
        (rng.range(0.4, 1.2), caller.clone()),
        (rng.range(0.4, 1.0), format!("{caller} 5NN {nr}")),
        (rng.range(0.4, 1.0), "TU 5NN 15".to_string()),
        (rng.range(0.3, 0.8), format!("TU {run}")),
    ]
}

/// Two overs of a conversation.
fn talk(calls: &[String; 2], rng: &mut Rng) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for turn in 0..2 {
        let said = gen_open_text(80, 260, rng, &|_| true).map_or_else(
            || gen_traffic(Traffic::Ragchew, 22.0, 30.0, 60.0, rng).text,
            |t| t.text,
        );
        let (me, you) = (&calls[turn], &calls[1 - turn]);
        out.push((
            rng.range(2.0, 5.0),
            format!("{you} DE {me} {said} {you} DE {me} K"),
        ));
    }
    out
}

/// The piece `number` (each one differs, and is the same in every run) of `seconds` s at 8 kHz with `stations` stations, the strongest ones 15 dB above the noise.
pub fn soak_piece(
    sound: SoakSound,
    stations: usize,
    calls: &[String],
    number: u64,
    seconds: f64,
) -> Vec<f32> {
    let n = (seconds.clamp(0.0, 3600.0) * 8000.0) as usize;
    let mut out = vec![0.0f32; n];
    if sound == SoakSound::Silence {
        return out;
    }
    let root = Rng::from_seed(0x50AC).fork(number);
    let tones = if sound == SoakSound::Noise {
        Vec::new()
    } else {
        soak_tones(stations)
    };
    for (i, tone) in tones.into_iter().enumerate() {
        let mut rng = root.fork(10 + i as u64);
        let mut own = [gen_callsign(&mut rng), gen_callsign(&mut rng)];
        let wpm = [rng.range(18.0, 32.0), rng.range(18.0, 32.0)];
        let mut db = rng.range(-WEAKEST_DB, 0.0);
        let mut at = rng.range(0.5, 6.0);
        let mut stay = 0;
        'piece: loop {
            let now = (at / STAY_S) as u64;
            if i > 0 && now > stay {
                stay = now;
                own = [gen_callsign(&mut rng), gen_callsign(&mut rng)];
                db = rng.range(-WEAKEST_DB, 0.0);
                at += rng.range(16.0, 40.0);
            }
            let beside = match i {
                0 => 0.0,
                _ => BESIDE_HZ[((number + stay) % 3) as usize],
            };
            let overs = match sound {
                SoakSound::Talk => talk(&own, &mut rng),
                _ => contest_qso(&own[0], calls, &mut rng),
            };
            for (k, (pause, text)) in overs.into_iter().enumerate() {
                // the station that calls sends the overs 0, 2 and 4, the other one stands a little beside it
                let who = k % 2;
                let keying = key_text(&encode_lossy(&text), &Fist::machine(wpm[who]), &mut rng);
                let from = ((at + pause) * 8000.0) as usize;
                let to = from + ((keying.duration_s + 0.1) * 8000.0) as usize;
                if to > n {
                    break 'piece;
                }
                let tx = TxParams::clean(tone + beside + 6.0 * who as f64);
                render_station(
                    &mut out[from..to],
                    &keying,
                    &tx,
                    0.0,
                    PRIMARY_AMPLITUDE * 10f64.powf(db / 20.0),
                    None,
                );
                at = to as f64 / 8000.0;
            }
        }
    }
    add_awgn(
        &mut out,
        awgn_sigma(PRIMARY_AMPLITUDE, 15.0),
        &mut root.fork(1),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(x: &[f32]) -> f64 {
        x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len().max(1) as f64
    }

    #[test]
    fn a_piece_is_always_the_same_and_the_next_one_is_another() {
        let calls = ["SP9ABC".to_string(), "DL1XYZ".to_string()];
        for sound in [SoakSound::Contest, SoakSound::Talk, SoakSound::Noise] {
            let piece = |k| soak_piece(sound, 3, &calls, k, 20.0);
            assert_eq!(piece(1).len(), 160_000);
            assert!(piece(1) == piece(1), "{sound:?}");
            assert!(piece(1) != piece(2), "{sound:?}");
        }
        let silence = soak_piece(SoakSound::Silence, 3, &calls, 1, 2.0);
        assert!(silence.len() == 16_000 && silence.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_stations_are_louder_than_the_noise_and_stand_on_their_own_tones() {
        let of = |sound| power(&soak_piece(sound, 4, &[], 1, 60.0));
        assert!(of(SoakSound::Contest) > 1.02 * of(SoakSound::Noise));
        assert!(of(SoakSound::Talk) > 1.02 * of(SoakSound::Noise));
        let tones = soak_tones(16);
        assert_eq!(tones.len(), 16);
        assert!((tones[0] - 600.0).abs() < 1e-9);
        for (i, a) in tones.iter().enumerate() {
            assert!((250.0..3300.0).contains(a), "{tones:?}");
            assert!(tones[..i].iter().all(|b| (a - b).abs() > 100.0));
        }
    }
}
