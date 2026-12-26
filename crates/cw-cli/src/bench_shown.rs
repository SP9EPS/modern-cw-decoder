//! What the display shows of a clip in the end (`--context` with the suites `tokens-v1` and `pause-v1`): the characters as they came,
//! and in place of those of a revised transmission the text of the context or of the second opinion.

use crate::bench_ctx::{clip_parts, context_config};
use crate::bench_pileup::{engine_events, Observed};
use crate::cmd_bench::BenchArgs;
use crate::cmd_decode::{stretch_of, RevOut};
use anyhow::{bail, Result};
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_engine::{ContextConfig, DecoderKind, EngineEvent, EngineParts, Mode};
use cw_lang::revised::{takes_all, WordBorders};
use serde_json::json;

/// The context of a run, loaded once for all its clips.
pub(crate) struct Shown {
    context: ContextConfig,
    parts: EngineParts,
}

/// A clip as the display shows it.
pub(crate) struct ShownClip {
    pub(crate) obs: Vec<Observed>,
    /// Decode time in seconds.
    pub(crate) seconds: f64,
    /// Transmissions, or parts of one, with the text of the second opinion.
    pub(crate) second: u64,
}

impl Shown {
    /// The context of `--context`; `None` without it.
    pub(crate) fn new(a: &BenchArgs, decoder: &DecoderKind) -> Result<Option<Shown>> {
        if !a.context {
            return Ok(None);
        }
        if matches!(decoder, DecoderKind::Classic) {
            bail!("--context needs --decoder neural");
        }
        let context = context_config(a)?;
        let parts = clip_parts(decoder, Some(&context))?;
        Ok(Some(Shown { context, parts }))
    }

    /// Decodes a clip as [`crate::bench_pileup::decode_observed`] does, and puts the revisions in.
    pub(crate) fn decode(
        &self,
        audio: &[f32],
        mode: Mode,
        decoder: &DecoderKind,
    ) -> Result<ShownClip> {
        let with = Some((&self.context, self.parts.clone()));
        let (obs, others, seconds) = engine_events(audio, mode, decoder, None, with)?;
        let mut revs: Vec<Revised> = Vec::new();
        let mut again = 0;
        for x in others {
            if let EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                ctx_tokens,
                ctx_times,
                second,
                ..
            } = x
            {
                again += u64::from(second);
                let rev = RevOut {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    alternatives,
                    ctx_tokens,
                };
                revs.push(Revised {
                    channel,
                    rev,
                    times: ctx_times,
                });
            }
        }
        Ok(ShownClip {
            obs: with_revisions(obs, &revs),
            seconds,
            second: again,
        })
    }

    /// What `--out` says about the context.
    pub(crate) fn json(&self, second: u64) -> serde_json::Value {
        let c = &self.context;
        json!({
            "lm": c.lm_path.display().to_string(), "lm_weight": c.lm_weight, "call_bonus": c.call_bonus,
            "length_bonus": c.length_bonus, "beam": c.beam, "rolling": c.rolling,
            "second": c.second.as_ref().map(|_| second),
        })
    }
}

/// A revision as the engine reported it.
struct Revised {
    channel: u32,
    rev: RevOut,
    /// The times of its characters; empty when they are not known (a text of the context).
    times: Vec<f64>,
}

/// The characters with those of every revised transmission replaced by the tokens of its revision. These have their own times where
/// they are known; the others lie evenly between the first and the last character that is replaced.
fn with_revisions(obs: Vec<Observed>, revs: &[Revised]) -> Vec<Observed> {
    let mut channels: Vec<u32> = obs.iter().map(|o| o.channel).collect();
    channels.sort_unstable();
    channels.dedup();
    let mut out: Vec<Observed> = Vec::with_capacity(obs.len());
    for channel in channels {
        let mut of: Vec<&Observed> = obs.iter().filter(|o| o.channel == channel).collect();
        of.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
        let mut taken = vec![false; of.len()];
        // (time, order, whether a whole text is gone here, characters), as in `revised_tokens`
        let mut items: Vec<(f64, u8, bool, Vec<Observed>)> = Vec::new();
        for r in revs.iter().filter(|r| r.channel == channel) {
            let (before, replaced) = stretch_of(&r.rev, of.iter().map(|o| &o.ch));
            let at = |i: Option<&usize>| i.map(|&i| of[i].ch.time_s);
            let from = at(replaced.first()).unwrap_or(r.rev.t_start);
            let to = at(replaced.last()).unwrap_or(r.rev.t_end);
            let step = (to - from) / (r.rev.ctx_tokens.len().max(2) - 1) as f64;
            let new = r.rev.ctx_tokens.iter().enumerate().map(|(k, t)| {
                let time_s = r.times.get(k).copied();
                Observed {
                    channel,
                    freq_hz: of[0].freq_hz,
                    ch: DecodedChar::new(*t, time_s.unwrap_or(from + k as f64 * step), 1.0),
                    emit_s: r.rev.t_end,
                }
            });
            let mut text: Vec<Observed> = before.iter().map(|&i| of[i].clone()).collect();
            // the space of a pause is before the first character, wherever that is
            let first = r.times.first().copied().unwrap_or(from);
            for space in &mut text {
                space.ch.time_s = space.ch.time_s.min(first);
            }
            text.extend(new);
            items.push((r.rev.t_start, 0, takes_all(&r.rev.raw, &r.rev.ctx), text));
            for i in before.into_iter().chain(replaced) {
                taken[i] = true;
            }
        }
        let left = of.iter().zip(&taken).filter(|(_, taken)| !**taken);
        items.extend(left.map(|(o, _)| (o.ch.time_s, 1, false, vec![(*o).clone()])));
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // the times of the two decoders differ a little: the order of the text counts
        let mut now = f64::NEG_INFINITY;
        let mut borders = WordBorders::default();
        for (_, _, gone, text) in items {
            if gone {
                borders.gone();
            }
            for mut o in text {
                now = now.max(o.ch.time_s);
                o.ch.time_s = now;
                if borders.missing_before(o.ch.token == SPACE) {
                    let mut space = o.clone();
                    space.ch = DecodedChar::new(SPACE, now, 1.0);
                    out.push(space);
                }
                out.push(o);
            }
        }
    }
    out.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::chars_to_string;
    use cw_core::token::encode;

    fn seen(channel: u32, text: &str, from_s: f64) -> Vec<Observed> {
        let of = |(k, t): (usize, &u8)| Observed {
            channel,
            freq_hz: 600.0 + f64::from(channel),
            ch: DecodedChar::new(*t, from_s + 0.1 * k as f64, 0.5),
            emit_s: 0.0,
        };
        let tokens = encode(text).unwrap();
        tokens.iter().enumerate().map(of).collect()
    }

    fn rev(channel: u32, t_start: f64, t_end: f64, ctx: &str) -> Revised {
        Revised {
            channel,
            rev: RevOut {
                t_start,
                t_end,
                raw: String::new(),
                ctx: ctx.into(),
                alternatives: Vec::new(),
                ctx_tokens: encode(ctx).unwrap(),
            },
            times: Vec::new(),
        }
    }

    fn text(obs: &[Observed], channel: u32) -> String {
        let of = obs.iter().filter(|o| o.channel == channel);
        chars_to_string(&of.map(|o| o.ch.clone()).collect::<Vec<_>>())
    }

    #[test]
    fn a_revision_takes_the_place_of_the_characters_of_its_channel() {
        let mut obs = seen(1, "CQ K1AEC", 1.0);
        obs.extend(seen(2, "TEST", 1.2));
        obs.extend(seen(1, "TU", 5.0));
        let out = with_revisions(obs.clone(), &[rev(1, 1.0, 1.7, "CQ K1ABC")]);
        assert_eq!(
            (text(&out, 1), text(&out, 2)),
            ("CQ K1ABCTU".into(), "TEST".into())
        );
        assert!(out
            .iter()
            .all(|o| (o.freq_hz - 600.0 - f64::from(o.channel)).abs() < 1e-9));
        assert!(out.windows(2).all(|w| w[0].ch.time_s <= w[1].ch.time_s));
        // an empty text takes the characters away; without revisions nothing changes
        let out = with_revisions(obs.clone(), &[rev(2, 1.2, 1.5, "")]);
        assert_eq!(text(&out, 2), "");
        // ... and what was sent before and after it are two words
        let mut noise = rev(1, 1.6, 1.7, "");
        noise.rev.raw = "EC".into();
        let out = with_revisions(obs.clone(), &[noise]);
        assert_eq!(text(&out, 1), "CQ K1A TU");
        assert_eq!(with_revisions(obs.clone(), &[]).len(), obs.len());
    }

    #[test]
    fn the_characters_of_a_revision_are_where_they_were_sent() {
        let mut obs = seen(1, "K1AEC", 2.0);
        // the space of a pause has the time of the letter after it
        obs.extend(seen(1, "TU", 9.0));
        obs.insert(5, obs[5].clone());
        obs[5].ch.token = cw_core::token::SPACE;
        let times = |out: &[Observed]| out.iter().map(|o| o.ch.time_s).collect::<Vec<_>>();
        // a transmission ends 1.5 s after its last character: a text without times ends with that character
        let out = with_revisions(obs.clone(), &[rev(1, 1.9, 3.9, "K1ABC/P")]);
        assert_eq!(text(&out, 1), "K1ABC/P TU");
        let t = times(&out);
        assert!(
            (t[0] - 2.0).abs() < 1e-9 && (t[6] - 2.4).abs() < 1e-9,
            "{t:?}"
        );
        // one with times has its own; the space stays before it, also when it begins earlier than the old text
        let mut r = rev(1, 8.9, 10.6, "TU E");
        r.times = vec![8.2, 9.1, 9.3, 9.5];
        r.rev.raw = "TU".into();
        let out = with_revisions(obs.clone(), &[r]);
        assert_eq!(text(&out, 1), "K1AEC TU E");
        let t = times(&out);
        assert!(
            (t[5] - 8.2).abs() < 1e-9 && (t[9] - 9.5).abs() < 1e-9,
            "{t:?}"
        );
        // two texts one after another keep their order, whatever their times
        let (mut a, mut b) = (rev(1, 1.9, 2.15, "K1"), rev(1, 2.2, 3.9, "ABC"));
        (a.times, b.times) = (vec![2.0, 2.3], vec![2.1, 2.4, 2.5]);
        let out = with_revisions(obs, &[b, a]);
        assert_eq!(text(&out, 1), "K1ABC TU");
        assert!(times(&out).is_sorted());
    }
}
