//! The callsigns that were heard lately (SPEC §35, "Znaki słyszane niedawno"): a station that was read with certainty is likely to
//! come again, soon on the same channel, or later on another one.

use super::calls::{CallTree, Chances};
use super::config::SecondConfig;
use cw_core::token::SPACE;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Callsigns that are remembered.
const MOST: usize = 2000;
/// The last callsigns of a channel.
const LAST: usize = 8;
/// The shares are those of about the last so many callsigns,
const LATELY: f64 = 200.0;
/// as if so many more had been heard for the first time.
const DOUBT: f64 = 5.0;

/// The callsigns that a channel has heard, and those of the other channels of the same receiver ([`HeardCalls::channel`]).
#[derive(Clone, Debug, Default)]
pub struct HeardCalls {
    /// The last ones of the channel (their nodes in the list), the newest one at the end.
    here: VecDeque<u32>,
    all: Arc<Mutex<Heard>>,
}

impl HeardCalls {
    /// Another channel: it has heard nothing itself, but knows what the others hear.
    pub fn channel(&self) -> HeardCalls {
        HeardCalls {
            here: VecDeque::new(),
            all: Arc::clone(&self.all),
        }
    }

    /// From now on every channel knows what the others have heard since the last call. Whoever runs the channels calls it while
    /// none of them is at work: so it does not matter which one worked first.
    pub fn share(&self) {
        self.all().share();
    }

    /// Whether a callsign is one of the last ones of the channel.
    #[cfg(test)]
    pub(super) fn knows(&self, calls: &CallTree, call: &[u8]) -> bool {
        calls.node_of(call).is_some_and(|k| self.here.contains(&k))
    }

    fn all(&self) -> MutexGuard<'_, Heard> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The callsigns of a text that is certain (tokens) and ended at `at_s`.
    pub(super) fn hear(&mut self, calls: &CallTree, text: &[u8], at_s: f64) {
        for word in text.split(|t| *t == SPACE) {
            if !calls.is_call(word) {
                continue;
            }
            let Some(k) = calls.node_of(word) else {
                continue;
            };
            let known = self.here.iter().position(|x| *x == k);
            self.all().new.push((at_s, k, known.is_some()));
            if let Some(i) = known {
                self.here.remove(i);
            } else if self.here.len() == LAST {
                self.here.pop_front();
            }
            self.here.push_back(k);
        }
    }

    /// The chances of the list for the next callsign of the channel; `None` as long as nothing is known.
    pub(super) fn chances(&self, calls: &CallTree, cfg: &SecondConfig) -> Option<Chances> {
        let all = self.all();
        // how many callsigns of the list one of them weighs, so that together they come as often as they did
        let n = calls.len() as f64;
        let (here, before) = (all.here.odds(), all.before.odds());
        let everywhere = cfg.heard * before * n / all.last.len().max(1) as f64;
        let channel = cfg.heard_here * here * (1.0 + before) * n / self.here.len().max(1) as f64;
        let more = all.last.keys().map(|k| (*k, everywhere));
        let last = self.here.iter().map(|k| (*k, channel));
        (everywhere > 0.0 || channel > 0.0).then(|| calls.chances(more.chain(last)))
    }
}

/// How many of the last callsigns were known.
#[derive(Debug, Default)]
struct Share {
    known: f64,
    all: f64,
}

impl Share {
    fn count(&mut self, known: bool) {
        let keep = 1.0 - 1.0 / LATELY;
        self.known = self.known * keep + f64::from(u8::from(known));
        self.all = self.all * keep + 1.0;
    }

    /// Known ones for each one that was not (always below LATELY / DOUBT).
    fn odds(&self) -> f64 {
        self.known / (self.all - self.known + DOUBT)
    }
}

/// The callsigns heard on all channels.
#[derive(Debug, Default)]
struct Heard {
    /// Not shared yet: the time, the callsign (its node), and whether it was one of the last ones of its channel.
    new: Vec<(f64, u32, bool)>,
    /// The number of the last event with a callsign, and the callsigns by these numbers.
    last: BTreeMap<u32, u64>,
    order: BTreeMap<u64, u32>,
    events: u64,
    /// Of all callsigns: those that were among the last ones of their channel;
    here: Share,
    /// of the others: those that had been heard on any channel.
    before: Share,
}

impl Heard {
    fn share(&mut self) {
        let mut new = std::mem::take(&mut self.new);
        new.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        for (_, call, here) in new {
            self.here.count(here);
            if !here {
                self.before.count(self.last.contains_key(&call));
            }
            self.events += 1;
            if let Some(old) = self.last.insert(call, self.events) {
                self.order.remove(&old);
            }
            self.order.insert(self.events, call);
            if self.last.len() > MOST {
                if let Some((_, oldest)) = self.order.pop_first() {
                    self.last.remove(&oldest);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::code::tokens;
    use super::*;
    use cw_core::token::encode;

    /// The chance of a callsign.
    fn chance(t: &CallTree, c: &Chances, call: &str) -> f32 {
        let (mut k, mut p) = (0, 1.0);
        for s in tokens(call).unwrap() {
            k = t.step(k, s);
            p *= c.step(k);
        }
        p * c.ends(k)
    }

    /// A list of `n` callsigns.
    fn list(n: u32) -> (Vec<String>, CallTree) {
        let letter = |i: u32| char::from(65 + (i % 26) as u8);
        let names: Vec<String> = (0..n)
            .map(|i| format!("K{}{}{}", i / 676, letter(i / 26), letter(i)))
            .collect();
        let calls = CallTree::new(names.iter().map(String::as_str));
        assert_eq!(calls.len(), n as usize);
        (names, calls)
    }

    fn text(calls: &[&String]) -> Vec<u8> {
        let words: Vec<&str> = calls.iter().map(|c| c.as_str()).collect();
        encode(&words.join(" ")).unwrap()
    }

    #[test]
    fn a_callsign_that_comes_again_on_other_channels_becomes_likely() {
        let ((names, calls), cfg) = (list(1000), SecondConfig::default());
        let heard = HeardCalls::default();
        assert!(heard.chances(&calls, &cfg).is_none());
        // twenty stations call on ten channels each
        for i in 0..200 {
            let mut channel = heard.channel();
            channel.hear(&calls, &text(&[&names[i % 20]]), i as f64);
            heard.share();
        }
        let c = heard.chances(&calls, &cfg).unwrap();
        let [known, other] = [3, 500].map(|i| chance(&calls, &c, &names[i]));
        assert!(known > 0.03 && known < 0.05, "{known}");
        assert!(other > 0.0 && other < 0.0005, "{other}");
        let sum: f32 = names.iter().map(|n| chance(&calls, &c, n)).sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
    }

    #[test]
    fn on_a_channel_whose_callers_come_once_only_its_last_callsigns_are_likely() {
        let ((names, calls), cfg) = (list(1000), SecondConfig::default());
        let mut channel = HeardCalls::default();
        for i in 1..300 {
            // the station that calls CQ, and another one that answers every time
            channel.hear(&calls, &text(&[&names[0], &names[i]]), i as f64);
            channel.share();
        }
        let c = channel.chances(&calls, &cfg).unwrap();
        let [own, last, old, new] = [0, 299, 100, 700].map(|i| chance(&calls, &c, &names[i]));
        assert!(
            own > 10.0 * old && (last / own - 1.0).abs() < 1e-3,
            "{own} {last}"
        );
        // the callers of an hour ago are no more likely than anybody else
        assert!(
            old < 0.0012 && (new / old - 1.0).abs() < 1e-3,
            "{old} {new}"
        );
    }

    #[test]
    fn the_order_of_the_channels_does_not_matter() {
        let ((names, calls), cfg) = (list(50), SecondConfig::default());
        let run = |turned: bool| {
            let heard = HeardCalls::default();
            let mut channels = [heard.channel(), heard.channel()];
            for i in 0..40 {
                for n in if turned { [1, 0] } else { [0, 1] } {
                    // seven stations on each channel, and one that is heard on both
                    let call = [i % 7 + 10 * n, 30][usize::from(i % 5 == 4)];
                    channels[n].hear(&calls, &text(&[&names[call]]), (i + n) as f64);
                }
                heard.share();
            }
            channels.map(|c| format!("{:?}", c.chances(&calls, &cfg)))
        };
        let now = run(false);
        assert_eq!(now, run(true));
        assert_ne!(now[0], now[1]);
    }

    #[test]
    fn a_callsign_is_known_to_the_others_when_it_is_shared() {
        let ((names, calls), cfg) = (list(50), SecondConfig::default());
        let heard = HeardCalls::default();
        let mut channels = [heard.channel(), heard.channel()];
        let say = |c: &mut HeardCalls| c.hear(&calls, &text(&[&names[7]]), 0.0);
        channels.iter_mut().for_each(say);
        assert!(heard.chances(&calls, &cfg).is_none());
        heard.share();
        let c = heard.chances(&calls, &cfg).unwrap();
        assert!(chance(&calls, &c, &names[7]) > 1.2 * chance(&calls, &c, &names[8]));
    }

    #[test]
    fn the_oldest_callsigns_are_forgotten() {
        let (names, calls) = list(2100);
        let mut heard = HeardCalls::default();
        for n in names.iter().chain(&names[..50]) {
            heard.hear(&calls, &tokens(n).unwrap(), 0.0);
            heard.share();
        }
        // words that are no callsigns of the list are not remembered
        heard.hear(&calls, &encode("CQ TEST W1AW").unwrap(), 0.0);
        heard.share();
        assert_eq!(heard.here.len(), LAST);
        let all = heard.all();
        assert_eq!((all.last.len(), all.order.len()), (MOST, MOST));
        assert_eq!(all.events, 2150);
        let known = |n: &str| {
            all.last
                .contains_key(&calls.node_of(&tokens(n).unwrap()).unwrap())
        };
        assert!(known(&names[49]) && !known(&names[60]) && known(&names[2099]));
    }
}
