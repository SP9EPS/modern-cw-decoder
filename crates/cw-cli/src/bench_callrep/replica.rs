//! The replica of the engine's transmission cutting on the model's rows (greedy check, beam ceiling).

use super::*;

/// `log_softmax` of one frame of logits, appended to `out` (the same arithmetic as the
/// context buffer's).
pub(super) fn push_log_softmax(logits: &[f32], out: &mut Vec<f32>) {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max.is_finite() {
        out.extend(std::iter::repeat_n(f32::NEG_INFINITY, logits.len()));
        return;
    }
    let lse = max + logits.iter().map(|&v| (v - max).exp()).sum::<f32>().ln();
    out.extend(logits.iter().map(|&v| v - lse));
}

/// Greedy tokens of `T x VOCAB` rows: argmax per frame (lowest index on ties), repeats
/// collapsed, blanks dropped.
pub(super) fn greedy_tokens(rows: &[f32]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prev = usize::MAX;
    for r in rows.as_chunks::<VOCAB>().0 {
        let mut best = 0usize;
        for (i, &v) in r.iter().enumerate() {
            if v > r[best] {
                best = i;
            }
        }
        if best != prev && best != usize::from(BLANK) {
            out.push(best as u8);
        }
        prev = best;
    }
    out
}

/// The log-probability rows of the transmissions the run-time decoder cuts from `frames`: a
/// replica of `NeuralDecoder::push_frame` (GRU state cleared after 3 s without a character and
/// without key-down) and of `ContextBuf::frame` (silence before the first character skipped; a
/// transmission ends after 94 blank frames, or is cut at 3750 frames at a blank / 4250 in any
/// case). The last transmission ends with the stream.
#[cfg(test)]
pub(crate) fn transmission_rows(model: &Arc<Model>, frames: &[FeatFrame]) -> Result<Vec<Vec<f32>>> {
    Ok(transmission_rows_at(model, frames)?
        .into_iter()
        .map(|(_, r)| r)
        .collect())
}

/// [`transmission_rows`] with the output frame index at which each transmission starts.
pub(crate) fn transmission_rows_at(
    model: &Arc<Model>,
    frames: &[FeatFrame],
) -> Result<Vec<(u64, Vec<f32>)>> {
    let mut stream = ModelStream::new(Arc::clone(model));
    let mut done: Vec<(u64, Vec<f32>)> = Vec::new();
    let mut rows: Vec<f32> = Vec::new();
    let (mut blank_run, mut key_quiet) = (0u64, 0u64);
    let (mut index, mut start) = (0u64, 0u64);
    for f in frames {
        let mut reset = false;
        stream
            .push(f, &mut |o| {
                let j = index;
                index += 1;
                let mut best = 0usize;
                for (i, &v) in o.logits.iter().enumerate() {
                    if v > o.logits[best] {
                        best = i;
                    }
                }
                blank_run = if best == usize::from(BLANK) {
                    blank_run + 1
                } else {
                    0
                };
                if o.key.iter().any(|&k| k > 0.0) {
                    key_quiet = 0;
                } else {
                    key_quiet += 1;
                }
                if blank_run.min(key_quiet) == SILENCE_RESET_FRAMES {
                    reset = true;
                }
                if rows.is_empty() {
                    if blank_run > 0 {
                        return; // silence before the first character
                    }
                    start = j;
                }
                push_log_softmax(o.logits, &mut rows);
                let n = rows.len() / VOCAB;
                let cut = n >= HARD_MAX_FRAMES || (n >= MAX_FRAMES && blank_run > 0);
                if blank_run >= END_BLANK_FRAMES || cut {
                    done.push((start, std::mem::take(&mut rows)));
                }
            })
            .map_err(|e| anyhow!("the model failed: {e}"))?;
        if reset {
            stream.reset_state();
        }
    }
    if !rows.is_empty() {
        done.push((start, rows));
    }
    Ok(done)
}

/// The hypotheses (best first, text) of one transmission for a beam width.
pub(super) fn hypotheses(rows: &[f32], beam: usize) -> Vec<String> {
    let n = *NS.last().unwrap_or(&1);
    beam_search(rows, beam, n, &NullScorer)
        .iter()
        .map(|h| decode(&h.tokens))
        .collect()
}
