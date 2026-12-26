//! The sender of a transmission, for the label column of the ragchew transcript (T18.6): the
//! rule is `cw_lang::qsonotes::paragraph_sender` (the callsign after `DE`, else the one before
//! the closing `K` / `KN`); nothing is guessed.

use cw_lang::qsonotes::{has_two_senders, paragraph_sender};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// The sender of a paragraph as far as its text says.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sender {
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first letter of the paragraph (names the paragraph).
    pub t_start: f64,
    /// The callsign.
    pub label: String,
    /// It is the operator's own callsign (the page writes "JA").
    pub mine: bool,
}

/// Words of one paragraph kept to find its sender (**, S7). A
/// paragraph ends at a pause of 3 s; 1024 words is about an hour of uninterrupted 18 wpm
/// keying, far more than any ordinary transmission, and the sender rule needs only a `DE` and
/// the callsign after it or the last two words. When a paragraph is longer, the oldest words
/// drop, so a `DE CALL` older than that no longer counts.
pub const MAX_PARA_WORDS: usize = 1024;

#[derive(Clone, Debug, Default)]
struct Para {
    t_start: f64,
    words: Vec<String>,
    label: Option<String>,
    /// Sent while the radio's PTT was on (T40.9): the sender is the operator whatever the text says.
    own: bool,
}

/// What is kept of a paragraph that is not the newest of its channel: a revision may still come for it.
#[derive(Clone, Debug)]
struct Older {
    t_start: f64,
    label: Option<String>,
    own: bool,
}

/// Older paragraphs kept per channel for the revisions that come after the next paragraph began.
const OLDER_KEPT: usize = 8;

/// Follows the words of the newest paragraph of each channel.
#[derive(Clone, Debug, Default)]
pub struct SenderTracker {
    my_call: String,
    paras: BTreeMap<u32, Para>,
    older: BTreeMap<u32, VecDeque<Older>>,
}

impl SenderTracker {
    /// A tracker; `my_call` is the operator's callsign (may be empty).
    pub fn new(my_call: &str) -> Self {
        SenderTracker {
            my_call: my_call.trim().to_uppercase(),
            paras: BTreeMap::new(),
            older: BTreeMap::new(),
        }
    }

    /// Changes the own callsign.
    pub fn set_my_call(&mut self, my_call: &str) {
        self.my_call = my_call.trim().to_uppercase();
    }

    /// A paragraph starts on `channel`.
    pub fn on_paragraph(&mut self, channel: u32, t_start: f64) {
        if let Some(p) = self.paras.get(&channel) {
            let o = self.older.entry(channel).or_default();
            o.push_back(Older {
                t_start: p.t_start,
                label: p.label.clone(),
                own: p.own,
            });
            if o.len() > OLDER_KEPT {
                o.pop_front();
            }
        }
        self.paras.insert(
            channel,
            Para {
                t_start,
                ..Para::default()
            },
        );
    }

    /// Drops the paragraph of a closed channel (no event can name it again).
    pub fn forget(&mut self, channel: u32) {
        self.paras.remove(&channel);
        self.older.remove(&channel);
    }

    /// The number of paragraphs and of words kept (for tests).
    pub fn retained(&self) -> (usize, usize) {
        (
            self.paras.len(),
            self.paras.values().map(|p| p.words.len()).sum(),
        )
    }

    /// The newest paragraph of `channel` was sent by the operator (the PTT of the radio was on, T40.9): its sender is the operator from now
    /// on, whatever the text says. Returns the sender event the first time (`None` when there is no paragraph or it is already marked).
    pub fn mark_own(&mut self, channel: u32) -> Option<Sender> {
        let p = self.paras.get_mut(&channel)?;
        if p.own {
            return None;
        }
        p.own = true;
        p.label = None;
        Some(Sender {
            channel,
            t_start: p.t_start,
            label: self.my_call.clone(),
            mine: true,
        })
    }

    /// A revision changed the text of the paragraph that began at `para_t_start`: `words` are its finished words as the page shows them now.
    /// The label is made from them again (the own transmission stays the operator's). Returns the sender when the label changed; an
    /// empty label when the corrected text takes it away. Only the newest paragraph keeps its words; an older one is judged by the
    /// words given.
    pub fn on_revision(
        &mut self,
        channel: u32,
        para_t_start: f64,
        words: &[String],
    ) -> Option<Sender> {
        let mut kept: Vec<String> = words.to_vec();
        if kept.len() > MAX_PARA_WORDS {
            kept.drain(..kept.len() - MAX_PARA_WORDS);
        }
        let refs: Vec<&str> = kept.iter().map(String::as_str).collect();
        let fresh = paragraph_sender(&refs);
        let my_call = self.my_call.clone();
        let eps = 1e-6;
        let (label, own, newest) = if let Some(p) = self
            .paras
            .get_mut(&channel)
            .filter(|p| (p.t_start - para_t_start).abs() < eps)
        {
            let old = p.label.clone();
            p.words = kept;
            (old, p.own, true)
        } else {
            let o = self
                .older
                .get_mut(&channel)?
                .iter_mut()
                .find(|o| (o.t_start - para_t_start).abs() < eps)?;
            (o.label.clone(), o.own, false)
        };
        if own || label == fresh {
            return None;
        }
        if newest {
            if let Some(p) = self.paras.get_mut(&channel) {
                p.label = fresh.clone();
            }
        } else if let Some(o) = self.older.get_mut(&channel).and_then(|v| {
            v.iter_mut()
                .find(|o| (o.t_start - para_t_start).abs() < eps)
        }) {
            o.label = fresh.clone();
        }
        Some(Sender {
            channel,
            t_start: para_t_start,
            mine: fresh
                .as_deref()
                .is_some_and(|l| !my_call.is_empty() && l.eq_ignore_ascii_case(&my_call)),
            label: fresh.unwrap_or_default(),
        })
    }

    /// A word of the paragraph is finished. Returns the sender when it is now known or changed.
    pub fn on_word(&mut self, channel: u32, word: &str) -> Option<Sender> {
        let p = self.paras.get_mut(&channel)?;
        if p.own {
            return None;
        }
        p.words.push(word.to_string());
        if p.words.len() > MAX_PARA_WORDS {
            p.words.remove(0);
        }
        let refs: Vec<&str> = p.words.iter().map(String::as_str).collect();
        let Some(label) = paragraph_sender(&refs) else {
            // a label that was announced and the paragraph turned out to have two senders: an empty
            // label takes it back (a label whose `DE` only dropped out of the kept words stays)
            if has_two_senders(&refs) {
                return p.label.take().map(|_| Sender {
                    channel,
                    t_start: p.t_start,
                    label: String::new(),
                    mine: false,
                });
            }
            return None;
        };
        if p.label.as_deref() == Some(label.as_str()) {
            return None;
        }
        p.label = Some(label.clone());
        Some(Sender {
            channel,
            t_start: p.t_start,
            mine: !self.my_call.is_empty() && label.eq_ignore_ascii_case(&self.my_call),
            label,
        })
    }
}

/// The JSON event of a sender: `{"type":"sender","channel":0,"t_start":1.0,"label":"G3XYZ","mine":false}`.
pub fn sender_json(s: &Sender) -> String {
    #[derive(Serialize)]
    struct E<'a> {
        r#type: &'static str,
        #[serde(flatten)]
        s: &'a Sender,
    }
    serde_json::to_string(&E {
        r#type: "sender",
        s,
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_paragraph_sent_while_the_ptt_was_on_belongs_to_the_operator_whatever_it_says() {
        let mut t = SenderTracker::new("sp9xyz");
        t.on_paragraph(0, 4.0);
        let own = t.mark_own(0).unwrap();
        assert!(own.mine && own.label == "SP9XYZ" && (own.t_start - 4.0).abs() < 1e-9);
        assert!(t.mark_own(0).is_none(), "once");
        assert!(
            feed(&mut t, "CQ DE G3XYZ K").is_empty(),
            "the text does not name another sender"
        );
        assert!(t.mark_own(7).is_none(), "no paragraph on that channel");
        t.on_paragraph(0, 9.0);
        assert_eq!(
            feed(&mut t, "DE G3XYZ").len(),
            1,
            "the next paragraph is judged by its text again"
        );
    }

    use super::*;

    fn feed(t: &mut SenderTracker, words: &str) -> Vec<Sender> {
        words
            .split(' ')
            .filter_map(|w| t.on_word(0, w))
            .collect::<Vec<_>>()
    }

    #[test]
    fn the_callsign_after_de_is_the_sender_and_is_announced_once() {
        let mut t = SenderTracker::new("");
        t.on_paragraph(0, 4.5);
        let got = feed(&mut t, "DL1ABC DE G3XYZ G3XYZ KN");
        assert_eq!(got.len(), 1);
        assert_eq!(
            sender_json(&got[0]),
            r#"{"type":"sender","channel":0,"t_start":4.5,"label":"G3XYZ","mine":false}"#
        );
    }

    #[test]
    fn a_paragraph_with_two_senders_loses_its_label() {
        let mut t = SenderTracker::new("");
        t.on_paragraph(0, 2.0);
        let got = feed(&mut t, "SP9ABC DE DL1XYZ 599 14 K DL1XYZ DE SP9ABC 599");
        // DL1XYZ was announced, then the turnover took the label back
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].label, "DL1XYZ");
        assert_eq!(got[1].label, "");
        // nothing more is announced for the rest of that paragraph
        assert!(feed(&mut t, "73 TU").is_empty());
    }

    #[test]
    fn the_callsign_before_the_closing_k_counts_and_nothing_is_guessed() {
        let mut t = SenderTracker::new("");
        t.on_paragraph(0, 1.0);
        assert!(feed(&mut t, "NAME HANS QTH BERLIN").is_empty());
        let got = feed(&mut t, "DL1ABC K");
        assert_eq!(got[0].label, "DL1ABC");
        // a word before a paragraph starts, or on another channel, names nobody
        assert!(t.on_word(7, "DE").is_none());
    }

    #[test]
    fn a_paragraph_keeps_a_bounded_number_of_words() {
        let mut t = SenderTracker::new("");
        t.on_paragraph(0, 1.0);
        let got = feed(&mut t, "G3XYZ DE G3XYZ");
        assert_eq!(got.len(), 1);
        for _ in 0..(3 * MAX_PARA_WORDS) {
            assert!(t.on_word(0, "BLAH").is_none());
        }
        assert_eq!(t.retained(), (1, MAX_PARA_WORDS));
        // a sender announced in the newest words still counts
        assert!(t.on_word(0, "DE").is_none());
        assert_eq!(t.on_word(0, "DL1ABC").unwrap().label, "DL1ABC");
        assert_eq!(t.retained(), (1, MAX_PARA_WORDS));
        t.forget(0);
        assert_eq!(t.retained(), (0, 0));
    }

    #[test]
    fn the_own_callsign_is_marked_and_a_new_paragraph_starts_afresh() {
        let mut t = SenderTracker::new("sp9xyz");
        t.on_paragraph(0, 1.0);
        let got = feed(&mut t, "G3XYZ DE SP9XYZ K");
        assert!(got[0].mine);
        t.on_paragraph(0, 20.0);
        assert!(feed(&mut t, "R TOM").is_empty());
        t.set_my_call("");
        let got = feed(&mut t, "DE SP9XYZ");
        assert!(!got[0].mine && got[0].t_start == 20.0);
    }

    #[test]
    fn a_revision_corrects_the_label_and_takes_it_away() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let mut t = SenderTracker::new("sp9xyz");
        t.on_paragraph(0, 4.0);
        // the network read a wrong callsign after DE
        let got = feed(&mut t, "CQ DE DL1A8C K");
        assert_eq!(got[0].label, "DL1A8C");
        // the revised text shows the right one
        let s = t.on_revision(0, 4.0, &words("CQ DE DL1ABC K")).unwrap();
        assert_eq!(
            (s.label.as_str(), s.t_start, s.mine),
            ("DL1ABC", 4.0, false)
        );
        assert!(t.on_revision(0, 4.0, &words("CQ DE DL1ABC K")).is_none());
        // it is the operator's callsign
        let s = t.on_revision(0, 4.0, &words("CQ DE SP9XYZ K")).unwrap();
        assert!(s.mine && s.label == "SP9XYZ");
        // the text that names nobody takes the label away: the empty label
        let s = t.on_revision(0, 4.0, &words("CQ TEST")).unwrap();
        assert_eq!((s.label.as_str(), s.mine), ("", false));
        assert!(t.on_revision(0, 4.0, &[]).is_none(), "nothing to take away");
        // the words after it go on from the corrected text
        assert!(feed(&mut t, "DE G3XYZ").iter().any(|s| s.label == "G3XYZ"));
        // no such paragraph, no such channel
        assert!(t.on_revision(0, 99.0, &words("DE G3XYZ")).is_none());
        assert!(t.on_revision(3, 4.0, &words("DE G3XYZ")).is_none());
    }

    #[test]
    fn a_revision_of_an_older_paragraph_and_of_an_own_one() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let mut t = SenderTracker::new("");
        t.on_paragraph(0, 1.0);
        feed(&mut t, "DE G3XYZ K");
        t.on_paragraph(0, 20.0);
        assert_eq!(feed(&mut t, "DE DL1ABC")[0].label, "DL1ABC");
        // the revision of the first one comes after the second began
        let s = t.on_revision(0, 1.0, &words("DE G3XYY K")).unwrap();
        assert_eq!((s.label.as_str(), s.t_start), ("G3XYY", 1.0));
        let s = t.on_revision(0, 1.0, &words("CQ")).unwrap();
        assert_eq!(s.label, "");
        // the newest one is untouched
        assert!(t.on_revision(0, 20.0, &words("DE DL1ABC")).is_none());
        // an own transmission stays the operator's
        let mut t = SenderTracker::new("sp9xyz");
        t.on_paragraph(0, 1.0);
        t.mark_own(0);
        assert!(t.on_revision(0, 1.0, &words("DE G3XYZ K")).is_none());
        t.on_paragraph(0, 9.0);
        assert!(t.on_revision(0, 1.0, &words("DE G3XYZ K")).is_none());
        assert_eq!(t.retained().0, 1);
        t.forget(0);
        assert!(t.on_revision(0, 1.0, &words("DE G3XYZ")).is_none());
    }
}
