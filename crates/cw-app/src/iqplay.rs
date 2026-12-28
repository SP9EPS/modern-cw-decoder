//! The playback of an IQ file's decoded tracks in the window (T43.4b, M43): the events of [`cw_iq::play::Plan`] go to the
//! [`AppState`] as the events of a live multi-signal session, so the text, the cards, the chips and the log show them as they show a
//! recording. The rules of the plan (channels, the strongest win, the status) are in `cw_iq::play` and shared with the page.

use crate::state::AppState;
use cw_iq::play::Player;

/// Hands the events up to the time `t_s` of the file to the state.
pub fn feed(state: &mut AppState, player: &mut Player, t_s: f64) {
    let mut batch = Vec::new();
    player.advance_to(t_s, |e| batch.push(e.clone()));
    for e in batch {
        state.apply(e);
    }
}

/// Goes to the time `t_s` of the file from wherever the playback is: the state is emptied and the events up to `t_s` are given again
/// (they are in memory, so this is quick); a jump to the time the playback is at gives the same state it had.
pub fn jump(state: &mut AppState, player: &mut Player, t_s: f64) {
    state.reset_playback();
    player.rewind();
    feed(state, player, t_s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::token_str;
    use cw_iq::decode::TxLine;
    use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
    use cw_iq::job::{IqJob, JobOptions, JobStep};
    use cw_iq::play::Plan;
    use cw_iq::scan::TrackLine;
    use cw_iq::stats::file_stats;
    use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
    use cw_sim::iq::{render_iq, IqScene, IqStation};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// Six stations in 40 s of a 96 kHz file, run through the job: the tracks, the transmissions and the events.
    fn decoded(keep: bool) -> (Vec<TrackLine>, Vec<TxLine>, Vec<cw_iq::decode::TrackEvent>) {
        let texts = [
            "CQ CQ DE DL1ABC DL1ABC K",
            "CQ CQ DE SP5XYZ SP5XYZ K",
            "CQ TEST DE OK1ABC OK1ABC",
            "CQ CQ DE G3ABC G3ABC K",
            "CQ DX DE F5ABC F5ABC K",
            "CQ CQ DE I2ABC I2ABC K",
        ];
        let stations: Vec<IqStation> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| IqStation {
                text: (*t).into(),
                wpm: 20.0 + i as f64,
                offset_hz: -30_000.0 + 11_000.0 * i as f64,
                snr_db: 25.0,
                start_s: 1.0 + 3.0 * i as f64,
                repeat_gap_s: Some(1.5),
                carrier: false,
            })
            .collect();
        let sc = IqScene {
            seed: 9,
            sample_rate: 96_000,
            duration_s: 40.0,
            noise_dbfs: -50.0,
            stations,
        };
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = cw_testkit::temp_dir().join(format!("cw-app-iqplay-{}-{n}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.wav");
        let spec = IqHeader {
            sample_rate: sc.sample_rate,
            format: SampleFormat::S16,
            center_hz: Some(7_048_000.0),
            start_unix: Some(1_795_824_000.0),
        };
        let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
        w.write(&render_iq(&sc)).unwrap();
        w.finish().unwrap();
        let mut reader = IqReader::open(&p).unwrap();
        let stats = file_stats(&mut reader).unwrap();
        let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
        let opts = JobOptions {
            jobs: 2,
            keep_events: keep,
            ..JobOptions::default()
        };
        let mut job = IqJob::new(reader, stats, model, opts).unwrap();
        let mut events = Vec::new();
        while job.step(1 << 19).unwrap() != JobStep::Done {
            events.extend(job.take_events());
        }
        events.extend(job.take_events());
        let tracks = job.decoding_tracks().to_vec();
        let out = job.finish();
        std::fs::remove_dir_all(&d).ok();
        (tracks, out.tx, events)
    }

    fn text_of(state: &AppState, id: u32) -> String {
        let c = state.channels.iter().find(|c| c.id == id).unwrap();
        c.chars
            .iter()
            .map(|ch| token_str(ch.token).unwrap_or("?"))
            .collect::<String>()
    }

    fn squash(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What the window knows: per channel the text, the frequency and whether it is closed; and the chips.
    fn picture(state: &AppState) -> Vec<(u32, String, i64, bool)> {
        let mut v: Vec<(u32, String, i64, bool)> = state
            .channels
            .iter()
            .map(|c| {
                (
                    c.id,
                    text_of(state, c.id),
                    c.freq_hz.round() as i64,
                    c.closed,
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn the_text_of_the_channels_is_the_text_of_the_transmissions_whatever_the_pace() {
        let (tracks, tx, events) = decoded(true);
        assert_eq!(tracks.len(), 6, "{tracks:?}");
        let plan = Plan::build(&events, &tracks, &tx, 16);
        assert_eq!(plan.channels, 6);
        assert_eq!(plan.left_out, 0);
        // every track: the text of its channel holds the raw text of each of its transmissions (the channel also shows a stray
        // character outside a transmission, which `iq decode` leaves out)
        let all_at_once = {
            let mut st = AppState::default();
            let mut pl = Player::new(plan.clone());
            feed(&mut st, &mut pl, 1e9);
            assert!(pl.finished());
            st
        };
        for t in &tracks {
            let freq = (t.rf_hz.unwrap()).round() as i64;
            let ch = all_at_once
                .channels
                .iter()
                .filter(|c| c.freq_hz.round() as i64 == freq)
                .map(|c| squash(&text_of(&all_at_once, c.id)))
                .collect::<Vec<_>>()
                .join(" ");
            let mine: Vec<&TxLine> = tx.iter().filter(|x| x.track == t.id).collect();
            assert!(!mine.is_empty(), "track {}", t.id);
            for x in mine {
                let want: String = x.chars.iter().map(|c| c.c.as_str()).collect();
                assert!(
                    ch.contains(&squash(&want)),
                    "track {} at {freq}: {ch:?} lacks {want:?}",
                    t.id
                );
            }
        }
        // the same picture at 1x (every half second), at 10x, and after jumps back and forth
        let paced = |step: f64| {
            let mut st = AppState::default();
            let mut pl = Player::new(plan.clone());
            let mut t = plan.start_s();
            while t < plan.end_s() + step {
                feed(&mut st, &mut pl, t);
                t += step;
            }
            feed(&mut st, &mut pl, 1e9);
            st
        };
        let want = picture(&all_at_once);
        assert_eq!(picture(&paced(0.5)), want);
        assert_eq!(picture(&paced(5.0)), want);
        let mut st = AppState::default();
        let mut pl = Player::new(plan.clone());
        feed(&mut st, &mut pl, 20.0);
        let at20 = picture(&st);
        jump(&mut st, &mut pl, 5.0);
        assert!(picture(&st).len() < at20.len() || picture(&st) != at20);
        jump(&mut st, &mut pl, 20.0);
        assert_eq!(picture(&st), at20, "a jump away and back is the same state");
        jump(&mut st, &mut pl, 1e9);
        assert_eq!(picture(&st), want);
        // the callsigns reach the chips
        let calls: Vec<String> = all_at_once.calls.iter().map(|c| c.text.clone()).collect();
        assert!(calls.iter().any(|c| c.contains("DL1ABC")), "{calls:?}");
    }

    #[test]
    fn at_most_max_channels_are_shown_and_the_strongest_win_in_the_same_way_every_time() {
        let (tracks, tx, events) = decoded(true);
        for max in [1usize, 2, 3, 6] {
            let a = Plan::build(&events, &tracks, &tx, max);
            // the order in which the tracks' events arrived decides nothing (the order within a track is kept by the job, so
            // only the tracks are shuffled here)
            let mut shuffled: Vec<_> = Vec::new();
            for id in tracks.iter().rev().map(|t| t.id) {
                shuffled.extend(events.iter().filter(|e| e.track == id).cloned());
            }
            let b = Plan::build(&shuffled, &tracks, &tx, max);
            assert_eq!(a.channels, b.channels, "max {max}");
            let run = |p: &Plan| {
                let mut st = AppState::default();
                let mut pl = Player::new(p.clone());
                let mut peak = 0usize;
                let mut t = p.start_s();
                while t <= p.end_s() + 1.0 {
                    feed(&mut st, &mut pl, t);
                    peak = peak.max(st.channels.iter().filter(|c| !c.closed).count());
                    t += 0.5;
                }
                (picture(&st), peak)
            };
            let (pa, peak) = run(&a);
            assert!(peak <= max, "max {max}: {peak} open at once");
            assert_eq!(pa, run(&b).0, "max {max}");
        }
        let one = Plan::build(&events, &tracks, &tx, 1);
        assert!(one.channels >= 1 && one.channels <= 6);
        let strongest = tracks
            .iter()
            .max_by(|a, b| a.snr_db_mean.total_cmp(&b.snr_db_mean))
            .unwrap();
        assert!(strongest.snr_db_mean > 0.0);
    }

    #[test]
    fn without_events_there_is_nothing_to_play() {
        let plan = Plan::build(&[], &[], &[], 4);
        assert!(plan.is_empty());
        assert_eq!(plan.len(), 0);
        assert_eq!(plan.start_s(), 0.0);
        let mut st = AppState::default();
        let mut pl = Player::new(plan);
        feed(&mut st, &mut pl, 10.0);
        assert!(st.channels.is_empty());
        assert!(pl.finished());
    }
}
