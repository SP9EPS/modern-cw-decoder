//! Settings of the second reading.

use crate::error::DecodeError;
use serde::{Deserialize, Serialize};

/// How fast the phase and the level of a channel wander.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    /// Random walk of the phase (rad²/s).
    pub phase: f64,
    /// Random walk of the level (dB²/s).
    pub level: f64,
}

/// Settings of the second reading. The default values are those of SPEC §35; the names are the ones used there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecondConfig {
    /// The longest clip (s); memory and time grow with its length.
    pub max_clip_s: f64,
    /// Tones without keying that are taken out, at most.
    pub carriers: usize,
    /// Range in which the tone of the station is looked for (Hz, on either side of the given one).
    pub tone_search_hz: f64,
    /// Range of the tone inside the clip (Hz, on either side of the given tone and of the common one).
    pub tone_half: f64,
    /// Cost of a change of the tone inside the clip (nats).
    pub tone_jump: f64,
    /// Share of the power of a stronger tone nearby that counts as noise.
    pub qrm: f64,
    /// Edge of the channel filter (Hz).
    pub channel_hz: f64,
    /// Noise floor relative to the local power of the signal.
    pub rho: f64,
    /// Share of the strongest marks nearby that this floor follows.
    pub rho_near: f64,
    /// Share of the carrier power that counts as noise.
    pub evm: f64,
    /// Step of the level (dB per frame of 16 ms).
    pub qsb_db: f64,
    /// Chance that a mark of the pass before is not there.
    pub p_off: f64,
    /// Slowest and fastest speed (WPM).
    pub wpm_lo: f64,
    /// See `wpm_lo`.
    pub wpm_hi: f64,
    /// A text slower than the first of these speeds (WPM) has to beat one that is not, and that one the same for the next.
    pub restarts_wpm: Vec<f64>,
    /// How much worse (nats for every second of the clip) the best path without a text from such a speed on may be than the one from
    /// `wpm_lo` on. When it is worse than that, the text is not looked for: it is a slow one.
    pub restart_loss: f64,
    /// Relative step between two speeds of the final pass.
    pub wpm_step: f64,
    /// The same for the comparison of the operator classes.
    pub class_step: f64,
    /// Lattice of the coarse pass (samples of 2 ms).
    pub coarse_step: usize,
    /// Steps of the lattice of the other passes for a dot of their highest speed.
    pub dot_steps: f64,
    /// Paths without a text: a score this far (nats) below the best one so far leads nowhere.
    pub dead: f64,
    /// The final pass takes the edges of the key from the paths without a text that are at most this much (nats) worse than the
    /// best one.
    pub edge: f64,
    /// A hypothesis of the final pass is dropped this far (nats) below the best one, each with the best that can follow.
    pub ahead: f64,
    /// Evidence of a mark (nats) from which on `ahead` grows, with the square root of the evidence.
    pub strong: f64,
    /// Where the final pass found nothing although something is there, it looks again, at most this many times,
    pub rounds: usize,
    /// the first time with `ahead` times this,
    pub again: f64,
    /// and every further time with `ahead` and the first time with `edge` times this.
    pub wider: f64,
    /// The work a clip may take: possible marks weighed for every second of it. A search that is behind goes on with narrower
    /// margins, and when all searches together have weighed that many, no further one begins.
    pub marks_per_s: f64,
    /// How strongly the callsigns heard before count (1 = as often as such ones come among the certain texts, 0 = not at all),
    pub heard: f64,
    /// and the last ones of the same channel.
    pub heard_here: f64,
    /// How many times as likely the next callsign of a conversation is one of the last ones that its own text has as any other one of the list (T67.60; 0 = the rule is
    /// off). Only [`SecondConfig::by_hand`],
    pub given: f64,
    /// and only callsigns of which every letter has at least this evidence (nats).
    pub given_evidence: f64,
    /// Whether a word that is one sign off such a callsign becomes it (T67.73), a wrong copy of what the station has sent before. Only with [`SecondConfig::given`].
    pub given_copies: bool,
    /// Whether a callsign that a slow hand has cut by long gaps is put together (T67.74), also over a silence; it does not depend on `call_spaces`. Only
    /// [`SecondConfig::by_hand`].
    pub slow_calls: bool,
    /// Whether a callsign that is on no list counts as given once the station has given it (T67.65); it does not work without `given`. Only
    /// [`SecondConfig::talk`].
    pub own_calls: bool,
    /// Whether a callsign with a stroke that was written apart is put together (T67.81): `SP9XYZ /P` = `SP9XYZ/P`. Only with [`SecondConfig::slow_calls`], whose place in the
    /// text and whose checks it uses.
    pub strokes: bool,
    /// The last word of a stretch that a border cuts inside is left to the next stretch, which reads it whole (T67.79), when it began at most so long before
    /// the end of the stretch (s); 0 = never. Only in a conversation in parts, not with [`SecondConfig::later_sound`]. A segment that takes such a word over
    /// counts its length from the first letter of the word, so no correction comes later than without the rule.
    pub carry_s: f64,
    /// Whether in such a conversation a transmission goes on over rows without a character while the key is still heard
    /// ([`crate::context::KEYED_BLANK_FRAMES`] at most; T67.79), so that the callsign of a slow or weak station is not cut in two.
    pub keyed: bool,
    /// Cost of a sign that lost its start (nats) at the start of a transmission,
    pub cut: f64,
    /// and how much more it costs in any other word.
    pub cut_word: f64,
    /// The chance that a callsign with such a sign needs to take the place of the word that was read (1 = never).
    pub cut_share: f64,
    /// Whether a callsign and what is sent next to it, written as one word, become words of their own.
    pub divide: bool,
    /// Whether a conversation knows more about the spaces beside a callsign and inside it (T67.59): of a word that the border of two parts cuts, too. Only
    /// [`SecondConfig::by_hand`]. Off also in [`SecondConfig::talk`]: its gain on recordings was too small.
    pub call_spaces: bool,
    /// Whether a conversation divides a general call that was sent in one go, `CQCQDE`, although no callsign is in it (T67.61). Only [`SecondConfig::by_hand`].
    pub general_calls: bool,
    /// Whether a long silence between two transmissions gets a space that nobody has written (T67.23).
    pub silence_space: bool,
    /// Whether a segment or a part of a conversation ([`SecondConfig::by_hand`]) is read when two seconds of the sound after it have come (T74.1b; SPEC §35,
    /// "Dźwięk za granicą"). Only where transmissions are cut into parts.
    pub later_sound: bool,
    /// Histories kept for every state of the final pass.
    pub hist: usize,
    /// Whether a channel expects keying by hand. Then it also reads the stretches of which the network is sure, and those by hand get the
    /// text of the reading: there the network can be sure of the letters and still be wrong about the gaps. And the letters that the
    /// network has written tell to which side of a border one belongs, because its delay is less even.
    pub by_hand: bool,
    /// How much less likely as a text (nats) the reading of such a stretch may be than that of the network when it takes its place.
    pub sure_loss: f64,
    /// Shortest break before the next transmission (dots).
    pub idle_dots: f64,
    /// Cost of a change of the speed between two characters (nats for a step of the coarse pass, for 4 % in the others).
    pub tempo_cost: f64,
    /// Cost of any change of the speed between two words (nats).
    pub leap: f64,
    /// Cost of the start of a transmission (nats).
    pub start_cost: f64,
    /// A machine whose best path leads by this much (nats) has won the comparison of the operator classes.
    pub lead: f64,
    /// Cost of an operator with ratios of his own (nats) in that comparison,
    pub class_cost: f64,
    /// and in the score of the final pass.
    pub fit_cost: f64,
    /// A class gets a final pass, too, when it is this close (nats) to the best one,
    pub close: f64,
    /// but at most this many besides the best one,
    pub others: usize,
    /// and at most this many behind the CW filter of a receiver, where a weak transmission has many more possible marks: a machine is read
    /// as well without them.
    pub others_behind: usize,
    /// Letter gaps of an unusual length: their share over that of the operator class.
    pub gap_tail: f64,
    /// Relative deviation of those letter gaps.
    pub gap_rel: f64,
    /// Chance that a word is a callsign of the list.
    pub p_list: f64,
    /// Chance that a word repeats the last callsign of the list.
    pub p_rep: f64,
    /// Whether the word right after a report (`5NN`, `599`, `ENN`) is a number of a contest and never a callsign of the list or the last one
    /// again: otherwise a number sent short (`9TT`) gets a letter in front and is a callsign.
    pub number_after_report: bool,
    /// Chance that a text is a conversation, for a reader that knows them ([`crate::second::SecondReader::with_talk`]).
    pub p_talk: f64,
    /// Chance that a word begins with this chance anew, whatever the words before it tell.
    pub p_turn: f64,
    /// `p_list` in a conversation.
    pub talk_list: f64,
    /// `p_rep` in a conversation.
    pub talk_rep: f64,
    /// Chance that a word of a conversation is one of the list of ordinary words.
    pub p_word: f64,
    /// In a foreign conversation only (T74.6c, each 0 = never): the share of the model of the English ones in a word that is in no list,
    pub p_english: f64,
    /// and the chance that a word is the one before it once more.
    pub p_twice: f64,
    /// How much of the character model is in the chances of these words: 0 = all are equally likely, 1 = the model alone tells them.
    pub word_power: f64,
    /// Weight of the network's evidence for a character.
    pub w_net: f64,
    /// Weight of the network's evidence for a word gap.
    pub w_space: f64,
    /// Limit of the network's evidence (nats).
    pub net_limit: f64,
    /// Variance of the level of the first mark (dB²).
    pub level_var: f64,
    /// Memory of the level over a break (s).
    pub level_memory_s: f64,
    /// Chance of a sudden change of the level.
    pub p_jump: f64,
    /// Variance of a sudden change of the level (dB²).
    pub v_jump: f64,
    /// Cost of a sudden change of the level where the level is known in advance (nats).
    pub jump_cost: f64,
    /// Chance that the phase starts anew.
    pub p_phase: f64,
    /// Most that a mark hidden by a fade costs (nats).
    pub miss: f64,
    /// Channels of the final pass; the best score wins.
    pub channels: Vec<Channel>,
    /// A further channel is tried when it explains the path of the first one at most this much worse (nats).
    pub other_channel: f64,
    /// Evidence (nats) that something needs of which nothing else tells that it is a text,
    pub lone: f64,
    /// and for every second of its length.
    pub lone_rate: f64,
    /// A transmission that the network does not hear is dropped this far (dB) below one that it hears.
    pub faint: f64,
    /// One or two characters at either end this far (dB) below their neighbour are dropped.
    pub ghost: f64,
    /// Evidence (nats) that a word of one letter with one or two marks needs when the network does not hear it (T67.58); 0 = the rule is off, as it is
    /// everywhere: with 60 the errors in weak signals grew a little (`docs/results/t6758-reguly.md`).
    pub stray: f64,
}

impl Default for SecondConfig {
    fn default() -> Self {
        SecondConfig {
            max_clip_s: 75.0,
            carriers: 3,
            tone_search_hz: 15.0,
            tone_half: 35.0,
            tone_jump: 12.0,
            qrm: 0.5,
            channel_hz: 50.0,
            rho: 0.4,
            rho_near: 0.5,
            evm: 0.05,
            qsb_db: 0.7,
            p_off: 0.3,
            wpm_lo: 10.0,
            wpm_hi: 50.0,
            restarts_wpm: vec![18.0, 28.0],
            restart_loss: 1e30,
            wpm_step: 0.05,
            class_step: 0.08,
            coarse_step: 4,
            dot_steps: 6.0,
            dead: 25.0,
            edge: 15.0,
            ahead: 14.0,
            strong: 60.0,
            rounds: 3,
            again: 2.5,
            wider: 1.6,
            marks_per_s: 1e6,
            heard: 2.0,
            heard_here: 0.1,
            given: 0.0,
            given_evidence: 8.0,
            given_copies: false,
            slow_calls: false,
            own_calls: false,
            strokes: false,
            carry_s: 0.0,
            keyed: false,
            cut: 4.6,
            cut_word: 2.5,
            cut_share: 0.7,
            divide: true,
            call_spaces: false,
            general_calls: false,
            silence_space: true,
            later_sound: false,
            hist: 4,
            by_hand: false,
            sure_loss: 3.0,
            idle_dots: 5.0,
            tempo_cost: 2.5,
            leap: 6.0,
            start_cost: 6.0,
            lead: 8.0,
            class_cost: 6.0,
            fit_cost: 4.0,
            close: 5.0,
            others: 3,
            others_behind: 0,
            gap_tail: 0.07,
            gap_rel: 0.5,
            p_list: 0.3,
            p_rep: 0.1,
            number_after_report: false,
            p_talk: 0.7,
            p_turn: 0.05,
            talk_list: 0.12,
            talk_rep: 0.03,
            p_word: 0.2,
            p_english: 0.0,
            p_twice: 0.0,
            word_power: 0.5,
            w_net: 0.25,
            w_space: 0.25,
            net_limit: 7.0,
            level_var: 1.0,
            level_memory_s: 0.8,
            p_jump: 0.05,
            v_jump: 40.0,
            jump_cost: 8.0,
            p_phase: 0.05,
            miss: 6.0,
            channels: vec![
                Channel {
                    phase: 3.0,
                    level: 8.0,
                },
                Channel {
                    phase: 10.0,
                    level: 60.0,
                },
            ],
            other_channel: 15.0,
            lone: 50.0,
            lone_rate: 12.0,
            faint: 10.0,
            ghost: 12.0,
            stray: 0.0,
        }
    }
}

impl SecondConfig {
    /// The settings for conversations (SPEC §35, "Rozmowy"): more of them are keyed by hand, and fewer words are callsigns. More histories
    /// with a narrower margin take about the same time, and a slow text, which is the usual one here, is not taken for a fast one.
    pub fn talk() -> Self {
        SecondConfig {
            ahead: 12.0,
            hist: 8,
            by_hand: true,
            call_spaces: false,
            general_calls: true,
            given: 0.3,
            given_copies: true,
            slow_calls: true,
            own_calls: true,
            strokes: true,
            carry_s: 5.0,
            keyed: true,
            restart_loss: 8.0,
            others_behind: 3,
            p_english: 0.2,
            p_twice: 0.03,
            ..SecondConfig::default()
        }
    }

    /// Evidence (nats) that a stretch of `seconds` needs when nothing else tells that it is a text.
    pub(super) fn alone(&self, seconds: f64) -> f64 {
        self.lone + self.lone_rate * seconds
    }

    /// An error for the first setting that is out of its range.
    pub fn check(&self) -> Result<(), DecodeError> {
        // chances that stand in a logarithm are neither 0 nor 1
        let (chance, open) = ((0.0, 1.0), (1e-6, 1.0 - 1e-6));
        let (nats, margin, factor) = ((0.0, 1e30), (1.0, 1e4), (1.0, 100.0));
        let ranges = [
            ("max_clip_s", self.max_clip_s, (1.0, 600.0)),
            ("carriers", self.carriers as f64, (0.0, 8.0)),
            ("carry_s", self.carry_s, (0.0, 5.0)),
            ("tone_search_hz", self.tone_search_hz, (0.0, 17.0)),
            ("tone_half", self.tone_half, (0.0, 59.0)),
            ("tone_jump", self.tone_jump, nats),
            ("qrm", self.qrm, chance),
            ("channel_hz", self.channel_hz, (20.0, 200.0)),
            ("rho", self.rho, chance),
            ("rho_near", self.rho_near, chance),
            ("evm", self.evm, chance),
            ("qsb_db", self.qsb_db, (0.05, 2.0)),
            ("p_off", self.p_off, open),
            ("wpm_lo", self.wpm_lo, (8.0, 60.0)),
            ("wpm_hi", self.wpm_hi, (self.wpm_lo, 60.0)),
            ("wpm_step", self.wpm_step, (0.02, 0.2)),
            ("class_step", self.class_step, (0.02, 0.2)),
            ("coarse_step", self.coarse_step as f64, (2.0, 8.0)),
            ("dot_steps", self.dot_steps, (1.0, 100.0)),
            ("dead", self.dead, margin),
            ("edge", self.edge, margin),
            ("ahead", self.ahead, margin),
            ("strong", self.strong, (1.0, 1e30)),
            ("marks_per_s", self.marks_per_s, (1.0, 1e30)),
            ("heard", self.heard, (0.0, 1e3)),
            ("heard_here", self.heard_here, (0.0, 1e3)),
            ("given", self.given, (0.0, 1e3)),
            ("given_evidence", self.given_evidence, nats),
            ("cut", self.cut, nats),
            ("cut_word", self.cut_word, nats),
            ("cut_share", self.cut_share, chance),
            ("rounds", self.rounds as f64, (0.0, 8.0)),
            ("again", self.again, factor),
            ("wider", self.wider, factor),
            ("hist", self.hist as f64, (1.0, 16.0)),
            ("sure_loss", self.sure_loss, nats),
            ("idle_dots", self.idle_dots, (1.0, 50.0)),
            ("tempo_cost", self.tempo_cost, nats),
            ("leap", self.leap, nats),
            ("start_cost", self.start_cost, nats),
            ("lead", self.lead, nats),
            ("class_cost", self.class_cost, nats),
            ("fit_cost", self.fit_cost, nats),
            ("close", self.close, nats),
            ("others", self.others as f64, (0.0, 3.0)),
            ("others_behind", self.others_behind as f64, (0.0, 3.0)),
            ("gap_tail", self.gap_tail, (0.0, 0.8)),
            ("gap_rel", self.gap_rel, (0.05, 2.0)),
            ("p_list", self.p_list, (0.0, 0.9)),
            ("p_rep", self.p_rep, (0.0, 0.99 - self.p_list)),
            ("p_talk", self.p_talk, chance),
            ("p_turn", self.p_turn, chance),
            ("talk_list", self.talk_list, (0.0, 0.5)),
            ("talk_rep", self.talk_rep, (0.0, 0.2)),
            ("p_word", self.p_word, (0.0, 0.29)),
            ("p_english", self.p_english, chance),
            // something has to be left for all other words
            (
                "p_twice",
                self.p_twice,
                (
                    0.0,
                    (0.995 - self.talk_list - self.talk_rep - self.p_word).min(0.05),
                ),
            ),
            ("word_power", self.word_power, chance),
            ("w_net", self.w_net, (0.0, 10.0)),
            ("w_space", self.w_space, (0.0, 10.0)),
            ("net_limit", self.net_limit, (0.0, 100.0)),
            ("level_var", self.level_var, (1e-3, 1e4)),
            ("level_memory_s", self.level_memory_s, (0.01, 1e4)),
            ("p_jump", self.p_jump, open),
            ("v_jump", self.v_jump, (1e-3, 1e4)),
            ("jump_cost", self.jump_cost, nats),
            ("p_phase", self.p_phase, open),
            ("miss", self.miss, nats),
            ("restarts_wpm", self.restarts_wpm.len() as f64, (0.0, 4.0)),
            ("restart_loss", self.restart_loss, nats),
            ("channels", self.channels.len() as f64, (1.0, 8.0)),
            ("other_channel", self.other_channel, nats),
            ("lone", self.lone, nats),
            ("lone_rate", self.lone_rate, nats),
            ("faint", self.faint, nats),
            ("ghost", self.ghost, nats),
            ("stray", self.stray, nats),
        ];
        let restarts = self
            .restarts_wpm
            .iter()
            .map(|x| ("restarts_wpm", *x, (self.wpm_lo, self.wpm_hi)));
        let walks = self
            .channels
            .iter()
            .flat_map(|c| [("phase", c.phase), ("level", c.level)])
            .map(|(name, x)| (name, x, (0.0, 1e4)));
        match ranges
            .into_iter()
            .chain(restarts)
            .chain(walks)
            .find(|(_, x, (lo, hi))| !(*lo..=*hi).contains(x))
        {
            Some((name, value, _)) => Err(DecodeError::Setting { name, value }),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_settings_are_valid_and_survive_json() {
        for c in [SecondConfig::default(), SecondConfig::talk()] {
            assert!(c.check().is_ok());
            let text = serde_json::to_string(&c).unwrap();
            assert_eq!(serde_json::from_str::<SecondConfig>(&text).unwrap(), c);
        }
        let c = SecondConfig::default();
        // a part of the settings changes only that part; an unknown name is an error
        let part: SecondConfig = serde_json::from_str(r#"{"ahead": 16}"#).unwrap();
        assert_eq!(part, SecondConfig { ahead: 16.0, ..c });
        assert!(serde_json::from_str::<SecondConfig>(r#"{"aheda": 12}"#).is_err());
    }

    #[test]
    fn only_a_conversation_knows_the_rules_of_the_foreign_ones() {
        let of = |c: SecondConfig| [c.p_english, c.p_twice].map(|p| (p * 100.0).round() as u32);
        assert_eq!(of(SecondConfig::default()), [0, 0]);
        assert_eq!(of(SecondConfig::talk()), [20, 3]);
    }

    #[test]
    fn only_a_conversation_counts_the_callsigns_of_no_list() {
        assert!(!SecondConfig::default().own_calls);
        assert!(SecondConfig::talk().own_calls);
    }

    #[test]
    fn a_setting_out_of_its_range_is_named() {
        let bad = |set: fn(&mut SecondConfig)| {
            let mut c = SecondConfig::default();
            set(&mut c);
            c.check().unwrap_err().to_string()
        };
        assert!(bad(|c| c.ahead = f64::NAN).contains("ahead"));
        assert!(bad(|c| c.hist = 0).contains("hist"));
        assert!(bad(|c| c.p_talk = 1.1).contains("p_talk"));
        assert!(bad(|c| c.p_word = 0.3).contains("p_word"));
        assert!(bad(|c| c.p_english = 1.1).contains("p_english"));
        assert!(bad(|c| c.p_twice = 0.06).contains("p_twice"));
        let mut c = SecondConfig::default();
        (c.talk_list, c.talk_rep, c.p_word) = (0.5, 0.2, 0.29);
        assert!(c.check().is_ok());
        c.p_twice = 0.05;
        assert!(c.check().unwrap_err().to_string().contains("p_twice"));
        assert!(bad(|c| c.p_jump = 0.0).contains("p_jump"));
        assert!(bad(|c| c.wpm_hi = 9.0).contains("wpm_hi"));
        assert!(bad(|c| c.restarts_wpm.push(70.0)).contains("restarts_wpm"));
        assert!(bad(|c| c.restarts_wpm = vec![20.0; 5]).contains("restarts_wpm"));
        assert!(bad(|c| c.restart_loss = -1.0).contains("restart_loss"));
        assert!(bad(|c| c.tone_search_hz = 18.0).contains("tone_search_hz"));
        assert!(bad(|c| c.channels.clear()).contains("channels"));
        assert!(bad(|c| c.channels[1].level = -1.0).contains("level"));
    }

    #[test]
    fn what_stands_alone_needs_more_evidence_the_longer_it_is() {
        let c = SecondConfig::default();
        assert!((c.alone(0.0) - 50.0).abs() < 1e-9 && (c.alone(2.5) - 80.0).abs() < 1e-9);
    }
}
