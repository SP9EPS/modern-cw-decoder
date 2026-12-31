//! A correction that reaches over the beginning of a row of the text is told in parts, one for each row (T67.84, SPEC §35 "Poprawka i wiersze"): a
//! transmission goes on while the key is heard, so its raw text may hold a pause after which both editions begin a row, and each of them draws a
//! revision inside one row. Only what is told to them changes: the final text of the engine is filled from the whole revisions before this.

use crate::EngineEvent;
use cw_core::decoder::DecodedChar;
use cw_core::token::decode;
use cw_lang::over::RowTracker;
use cw_lang::revised::{divide, RowPart};
use cw_lang::wf_letters::Stamp;
use std::collections::BTreeMap;

/// The characters of one channel since the time up to which its text is judged, and which of them begin a row.
struct Log {
    rows: RowTracker,
    chars: Vec<DecodedChar>,
    begins: Vec<bool>,
}

/// The characters of the open channels of an engine with a second opinion.
pub(crate) struct RowParts {
    stamp: Stamp,
    channels: BTreeMap<u32, Log>,
}

impl RowParts {
    /// No channel yet; `stamp`: how the decoder stamps its letters.
    pub(crate) fn new(stamp: Stamp) -> Self {
        RowParts {
            stamp,
            channels: BTreeMap::new(),
        }
    }

    /// Takes the events from `from` on, whose final texts are filled in, and puts the parts of a revision in its place where a row begins inside it.
    pub(crate) fn divide(&mut self, events: &mut Vec<EngineEvent>, from: usize) {
        let mut divided: Vec<(usize, Vec<EngineEvent>)> = Vec::new();
        for (i, event) in events.iter().enumerate().skip(from) {
            match event {
                EngineEvent::Char { channel, ch } => {
                    let stamp = self.stamp;
                    let log = self.channels.entry(*channel).or_insert_with(|| Log {
                        rows: RowTracker::new(Some(stamp)),
                        chars: Vec::new(),
                        begins: Vec::new(),
                    });
                    let begins = log.rows.on_char(ch);
                    log.chars.push(ch.clone());
                    log.begins.push(begins);
                }
                EngineEvent::Revision { channel, .. } => {
                    let Some(log) = self.channels.get(channel) else {
                        continue;
                    };
                    if let Some(parts) = parts_of(event, log) {
                        divided.push((i, parts));
                    }
                }
                EngineEvent::FinalText { channel, t, .. } => {
                    if let Some(log) = self.channels.get_mut(channel) {
                        let n = log.chars.partition_point(|c| c.time_s <= *t);
                        log.chars.drain(..n);
                        log.begins.drain(..n);
                    }
                }
                EngineEvent::ChannelClosed { channel, .. } => {
                    self.channels.remove(channel);
                }
                _ => {}
            }
        }
        // from the last on, so that the places before them stay
        for (i, parts) in divided.into_iter().rev() {
            events.splice(i..=i, parts);
        }
    }

    /// Bytes reserved (for memory-bound tests).
    pub(crate) fn buffer_bytes(&self) -> usize {
        use std::mem::size_of;
        self.channels
            .values()
            .map(|c| c.chars.capacity() * size_of::<DecodedChar>() + c.begins.capacity())
            .sum()
    }
}

/// The events that take the place of the revision `event`; `None` when it is told as it is.
fn parts_of(event: &EngineEvent, log: &Log) -> Option<Vec<EngineEvent>> {
    let EngineEvent::Revision {
        channel,
        t_start,
        t_end,
        raw_tokens,
        ctx_tokens,
        ctx_times,
        second,
        apart,
        ..
    } = event
    else {
        return None;
    };
    let times = (*t_start, *t_end);
    let parts = divide(
        &log.chars,
        &log.begins,
        times,
        raw_tokens,
        ctx_tokens,
        ctx_times,
    )?;
    let part = |(n, p): (usize, RowPart)| {
        let (raw, ctx) = (&raw_tokens[p.raw.clone()], &ctx_tokens[p.ctx.clone()]);
        // a revision of the context that changes nothing here says nothing
        if !*second && raw == ctx {
            return None;
        }
        let timed = ctx_times.len() == ctx_tokens.len();
        Some(EngineEvent::Revision {
            channel: *channel,
            t_start: p.t_start,
            t_end: p.t_end,
            raw: decode(raw),
            ctx: decode(ctx),
            alternatives: Vec::new(),
            raw_tokens: raw.to_vec(),
            ctx_tokens: ctx.to_vec(),
            ctx_times: if timed {
                ctx_times[p.ctx.clone()].to_vec()
            } else {
                Vec::new()
            },
            // letters that a word took with it to a later row are not taken away as noise: no sign stands there
            second: *second && !p.moved,
            apart: *apart && n == 0,
        })
    };
    Some(parts.into_iter().enumerate().filter_map(part).collect())
}
