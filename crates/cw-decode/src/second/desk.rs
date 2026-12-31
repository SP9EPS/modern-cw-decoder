//! Second readings that are made elsewhere (SPEC §35, "Osobny wątek roboczy strony"). The browser has no threads: a reading in the worker of the decoder would hold
//! up the text and the picture. Another worker of the page, with a reader of its own, makes it: a [`Desk`] takes the orders of the channels,
//! [`SecondReader::answer`] makes the reading of one, and both travel as bytes.

use super::calls::{Beside, OWN_SIGNS};
use super::live::GIVEN_CALLS;
use super::{tidy, Chances, Reading, SecondChar, SecondReader, Station};
use cw_core::consts::VOCAB;
use cw_core::morse::pattern;
use cw_core::token::{BLANK, SPACE};
use cw_lang::CharTable;
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What one reading is made of.
#[derive(Clone, Debug)]
pub(super) struct Order<'a> {
    /// The sound (8 kHz).
    pub audio: Cow<'a, [f32]>,
    /// The rows of the network from the start of the sound on.
    pub net: Cow<'a, [f32]>,
    /// The text of the network with its context (tokens).
    pub text: Cow<'a, [u8]>,
    /// Tone of the station, or one near it (Hz), and the other one at which it may be.
    pub tone_hz: f64,
    pub other_hz: Option<f64>,
    /// Whether the first word of the text begins in it, and whether the last one ends in it.
    pub whole: [bool; 2],
    /// Whether the network is sure of the text.
    pub sure: bool,
    /// Another station that sends close to ours at the same time in these rows of it, the part whose text is wanted, is taken out, and the sound is not
    /// read when that cannot be done.
    pub one_station: Option<[usize; 2]>,
    /// The tone to which the channel was tuned (Hz), before it followed the station.
    pub tuned_hz: f64,
    /// The tones of ours and of another station beside it (Hz) that the part before had.
    pub apart_hz: Option<[f64; 2]>,
    /// The chances of the callsigns.
    pub chances: Option<Cow<'a, Chances>>,
    /// What the part before it has told about the station.
    pub station: Option<Station>,
}

/// Where a channel leaves the orders of its second readings ([`SecondReader::with_desk`]) until another worker has made them. It is closed at first, and
/// closed again when nobody answers any more: then every reading is made where it is needed, also one that was ordered.
#[derive(Debug, Default)]
pub struct Desk(Mutex<Orders>);

#[derive(Debug, Default)]
struct Orders {
    open: bool,
    next: u64,
    /// Not handed out yet.
    new: VecDeque<(u64, Vec<u8>)>,
    /// The orders that somebody waits for, with the answer when it is there.
    asked: BTreeMap<u64, Option<Vec<u8>>>,
    left_out: usize,
}

/// An order that somebody waits for; it is given up with the value.
pub(super) struct Asked {
    desk: Arc<Desk>,
    id: u64,
}

/// What has come of an order.
pub(super) enum Answer {
    /// Nothing yet.
    Open,
    /// Nobody makes it: the reading is made where it was ordered.
    Refused,
    /// The reading; none when the sound cannot be read.
    Made(Option<Reading>),
}

impl Desk {
    fn orders(&self) -> MutexGuard<'_, Orders> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether another worker makes the readings from now on.
    pub fn set_open(&self, open: bool) {
        let mut orders = self.orders();
        orders.open = open;
        if !open {
            orders.new.clear();
        }
    }

    /// The next order, for [`SecondReader::answer`].
    pub fn take(&self) -> Option<Vec<u8>> {
        self.orders().new.pop_front().map(|x| x.1)
    }

    /// The answer to an order: whether somebody waits for it and it is not a refusal. One that nobody waits for any more is dropped.
    pub fn answer(&self, answer: Vec<u8>) -> bool {
        let Some(id) = In(&answer).u64() else {
            return false;
        };
        let made = matches!(reading_from(&answer), Answer::Made(_));
        match self.orders().asked.get_mut(&id) {
            Some(x @ None) => {
                *x = Some(answer);
                made
            }
            _ => false,
        }
    }

    /// How many orders have no answer yet.
    pub fn waiting(&self) -> usize {
        self.orders().asked.values().filter(|x| x.is_none()).count()
    }

    /// How many orders were given up because their answers had not come in time: the text of the network stayed.
    pub fn left_out(&self) -> usize {
        self.orders().left_out
    }

    /// Orders a reading of `reader`; `None` when the desk is closed.
    pub(super) fn ask(desk: &Arc<Desk>, reader: &SecondReader, order: &Order) -> Option<Asked> {
        if !desk.orders().open {
            return None;
        }
        let bytes = order.to_bytes(reader);
        let mut orders = desk.orders();
        let id = orders.next;
        orders.next += 1;
        orders.asked.insert(id, None);
        orders
            .new
            .push_back((id, [&id.to_le_bytes()[..], &bytes].concat()));
        Some(Asked {
            desk: Arc::clone(desk),
            id,
        })
    }
}

impl Asked {
    /// What has come of the order.
    pub fn answer(&self) -> Answer {
        let orders = self.desk.orders();
        match orders.asked.get(&self.id) {
            Some(Some(bytes)) => reading_from(bytes),
            Some(None) if orders.open => Answer::Open,
            _ => Answer::Refused,
        }
    }
}

impl Asked {
    /// The order is given up and nobody makes its reading ([`Desk::left_out`]).
    pub fn left_out(&self) {
        self.desk.orders().left_out += 1;
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let mut orders = self.desk.orders();
        orders.asked.remove(&self.id);
        orders.new.retain(|x| x.0 != self.id);
    }
}

impl SecondReader {
    /// The readings of its channels ([`crate::NeuralDecoder::with_second`]) are ordered at `desk` while that is open.
    pub fn with_desk(mut self, desk: Arc<Desk>) -> SecondReader {
        self.desk = Some(desk);
        self
    }

    /// Makes the reading of an order of a reader that was built as this one was ([`Desk::take`]). The answer is for [`Desk::answer`]. An order that is broken or of
    /// another reader is refused, and its reading is made where it was ordered.
    pub fn answer(&self, order: &[u8]) -> Vec<u8> {
        let mut bytes = In(order);
        let id = bytes.u64().unwrap_or(u64::MAX);
        let mut out = Out(id.to_le_bytes().to_vec());
        // the order says by its mark which of the two languages of a conversation it is for
        let readers = [Some(self), self.for_foreign()];
        let made = (readers.into_iter().flatten())
            .find_map(|r| Order::from_bytes(In(bytes.0), r).map(|order| r.make(&order)));
        match made {
            Some(reading) => out.reading(reading.as_ref()),
            None => out.0.push(REFUSED),
        }
        out.0
    }

    /// Whether its readings may be made elsewhere.
    pub(crate) fn has_desk(&self) -> bool {
        self.desk.is_some()
    }

    /// What tells a reader from another one: the settings, the list of callsigns, the number of ordinary words, and how each character model
    /// begins a text and a word of it.
    fn mark(&self) -> u64 {
        *self.mark.get_or_init(|| {
            let model = |t: &CharTable| {
                let start = t.start();
                let next = (0..VOCAB as u8).filter(|k| *k != BLANK);
                next.flat_map(|k| {
                    let then = t.then(start, k);
                    [t.ln_p(start, k), t.ln_p(then, SPACE)].map(|p| u64::from(p.to_bits()))
                })
                .collect::<Vec<_>>()
            };
            let talk = self.talk.as_ref().map(|t| (model(&t.table), t.words.len()));
            let settings = format!("{:?} {talk:?} {:?}", self.cfg, model(&self.table));
            // FNV-1a
            let bytes = settings.bytes().chain(self.calls.bytes());
            bytes.fold(0xcbf2_9ce4_8422_2325, |h, x| {
                (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3)
            })
        })
    }
}

/// The kinds of an answer.
const REFUSED: u8 = 0;
const UNREADABLE: u8 = 1;
const READ: u8 = 2;

impl Order<'_> {
    fn to_bytes(&self, reader: &SecondReader) -> Vec<u8> {
        let mut out = Out(Vec::with_capacity(
            4 * (self.audio.len() + self.net.len()) + 256,
        ));
        out.u64(reader.mark());
        out.f64(self.tone_hz);
        out.flag(self.other_hz.is_some());
        out.f64(self.other_hz.unwrap_or(0.0));
        for x in [self.whole[0], self.whole[1], self.sure] {
            out.flag(x);
        }
        out.flag(self.one_station.is_some());
        for x in self.one_station.unwrap_or_default() {
            out.u32(x);
        }
        out.f64(self.tuned_hz);
        out.tones(self.apart_hz);
        out.flag(self.chances.is_some());
        let more = self.chances.as_ref().map_or(&[][..], |c| c.more());
        out.u32(more.len());
        for (node, x) in more {
            out.u32(*node as usize);
            out.f64(*x);
        }
        let beside = self.chances.as_deref().and_then(Chances::beside);
        let (calls, each) = beside.map_or((&[][..], &[][..]), |(b, each)| (Beside::calls(b), each));
        out.u32(calls.len());
        for (call, x) in calls.iter().zip(each) {
            out.u32(call.len());
            out.0.extend_from_slice(call);
            out.f64(*x);
        }
        out.flag(self.station.is_some());
        out.f64(self.station.map_or(0.0, |s| s.wpm));
        out.u32(self.station.map_or(0, |s| s.class));
        out.u32(self.text.len());
        out.0.extend_from_slice(&self.text);
        out.f32s(&self.audio);
        out.f32s(&self.net);
        out.0
    }

    /// `None` when the bytes are no order of a reader like `reader`.
    fn from_bytes(mut x: In, reader: &SecondReader) -> Option<Order<'static>> {
        if x.u64()? != reader.mark() {
            return None;
        }
        let tone_hz = x.f64()?;
        let (has_other, other) = (x.flag()?, x.f64()?);
        let [begins, ends, sure] = [x.flag()?, x.flag()?, x.flag()?];
        let (is_one, part) = (x.flag()?, [x.u32()?, x.u32()?]);
        let (tuned_hz, apart_hz) = (x.f64()?, x.tones()?);
        let has_chances = x.flag()?;
        let n = x.u32()?;
        let more = (0..n)
            .map(|_| Some((x.u32()? as u32, x.f64()?)))
            .collect::<Option<Vec<_>>>()?;
        // the callsigns beside the list: not too many, not too long, and in the order in which [`Beside`] has them
        let n = x.u32()?;
        if n > GIVEN_CALLS || n > 0 && !has_chances {
            return None;
        }
        let (mut calls, mut each) = (Vec::<Vec<u8>>::new(), Vec::new());
        for _ in 0..n {
            let len = x.u32()?;
            let call = x.bytes(len)?.to_vec();
            let times = x.f64()?;
            let is_sign = |t: &u8| *t != SPACE && usize::from(*t) < VOCAB && pattern(*t).is_some();
            let is_ordered = calls.last().is_none_or(|last| *last < call);
            if !(1..=OWN_SIGNS).contains(&len)
                || !call.iter().all(is_sign)
                || !is_ordered
                || !(times.is_finite() && times >= 0.0)
            {
                return None;
            }
            calls.push(call);
            each.push(times);
        }
        let has_station = x.flag()?;
        let (wpm, class) = (x.f64()?, x.u32()?);
        let n = x.u32()?;
        let text = x.bytes(n)?.to_vec();
        let (audio, net) = (x.f32s()?, x.f32s()?);
        x.0.is_empty().then_some(Order {
            audio: audio.into(),
            net: net.into(),
            text: text.into(),
            tone_hz,
            other_hz: has_other.then_some(other),
            whole: [begins, ends],
            sure,
            one_station: is_one.then_some(part),
            tuned_hz,
            apart_hz,
            chances: has_chances.then(|| {
                Cow::Owned(match calls.is_empty() {
                    true => reader.calls.chances(more),
                    false => reader.beside(&calls).chances(&reader.calls, more, each),
                })
            }),
            station: has_station.then_some(Station { wpm, class }),
        })
    }
}

/// Bytes that are written, numbers with the lowest byte first.
struct Out(Vec<u8>);

impl Out {
    fn u32(&mut self, x: usize) {
        self.0.extend_from_slice(&(x as u32).to_le_bytes());
    }

    fn u64(&mut self, x: u64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }

    fn f64(&mut self, x: f64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }

    fn flag(&mut self, x: bool) {
        self.0.push(u8::from(x));
    }

    fn f32s(&mut self, x: &[f32]) {
        self.u32(x.len());
        for x in x {
            self.0.extend_from_slice(&x.to_le_bytes());
        }
    }

    fn reading(&mut self, reading: Option<&Reading>) {
        let Some(r) = reading else {
            self.0.push(UNREADABLE);
            return;
        };
        self.0.push(READ);
        self.f64(r.score);
        self.u32(r.class);
        self.u64(r.weighed as u64);
        self.u32(r.chars.len());
        for c in &r.chars {
            self.0.push(c.token);
            for x in [c.start_s, c.end_s, c.evidence, c.wpm, c.level_db, c.tone_hz] {
                self.f64(x);
            }
            self.flag(c.starts_word);
            self.flag(c.starts_transmission);
        }
        self.tones(r.apart_hz);
    }

    /// Two tones (Hz), if there are any.
    fn tones(&mut self, hz: Option<[f64; 2]>) {
        self.flag(hz.is_some());
        for hz in hz.unwrap_or_default() {
            self.f64(hz);
        }
    }
}

/// Bytes that are read; `None` when they are over.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (x, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(x)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|x| x[0])
    }

    fn u32(&mut self) -> Option<usize> {
        self.array().map(|x| u32::from_le_bytes(x) as usize)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn f64(&mut self) -> Option<f64> {
        self.array().map(f64::from_le_bytes)
    }

    /// What [`Out::tones`] has written.
    fn tones(&mut self) -> Option<Option<[f64; 2]>> {
        let (is_there, hz) = (self.flag()?, [self.f64()?, self.f64()?]);
        Some(is_there.then_some(hz))
    }

    fn flag(&mut self) -> Option<bool> {
        self.u8().map(|x| x != 0)
    }

    fn f32s(&mut self) -> Option<Vec<f32>> {
        let n = self.u32()?;
        let bytes = self.bytes(n.checked_mul(4)?)?;
        let numbers = bytes.as_chunks().0.iter();
        Some(numbers.map(|x| f32::from_le_bytes(*x)).collect())
    }
}

/// The answer in the bytes of [`SecondReader::answer`].
fn reading_from(bytes: &[u8]) -> Answer {
    let mut x = In(bytes);
    let mut read = || {
        x.u64()?; // the number of the order
        match x.u8()? {
            UNREADABLE => Some(None),
            READ => {
                let (score, class, weighed, n) = (x.f64()?, x.u32()?, x.u64()?, x.u32()?);
                let chars = (0..n)
                    .map(|_| {
                        Some(SecondChar {
                            token: x.u8()?,
                            start_s: x.f64()?,
                            end_s: x.f64()?,
                            evidence: x.f64()?,
                            wpm: x.f64()?,
                            level_db: x.f64()?,
                            tone_hz: x.f64()?,
                            starts_word: x.flag()?,
                            starts_transmission: x.flag()?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Some(Reading {
                    text: tidy::text(&chars),
                    chars,
                    score,
                    class,
                    weighed: weighed as usize,
                    apart_hz: x.tones()?,
                }))
            }
            _ => None,
        }
    };
    read().map_or(Answer::Refused, Answer::Made)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{audio, audio_by_hand, keyed, reader};
    use super::super::SecondConfig;
    use super::*;
    use cw_core::consts::VOCAB;
    use cw_core::token::encode;

    /// An order of `reader` for the sound of a text at 600 Hz.
    fn order<'a>(
        reader: &SecondReader,
        audio: &'a [f32],
        text: &str,
        other_hz: Option<f64>,
    ) -> Order<'a> {
        let node = reader.calls.node_of(&encode("K1ABC").unwrap()).unwrap();
        Order {
            audio: audio.into(),
            net: vec![0.0; 3 * VOCAB].into(),
            text: encode(text).unwrap().into(),
            tone_hz: 600.0,
            other_hz,
            whole: [true, false],
            sure: false,
            one_station: Some([0, 90]),
            tuned_hz: 600.0,
            apart_hz: None,
            chances: Some(Cow::Owned(
                reader.calls.chances([(node, 7.25), (node, 0.1)]),
            )),
            station: None,
        }
    }

    fn made(answer: Answer) -> Option<Reading> {
        match answer {
            Answer::Made(reading) => reading,
            Answer::Open => panic!("no answer"),
            Answer::Refused => panic!("refused"),
        }
    }

    #[test]
    fn a_reading_that_was_made_elsewhere_is_the_same_one() {
        for (by_hand, other_hz) in [(false, None), (false, Some(700.0)), (true, None)] {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            // two readers that know nothing of each other
            let [here, there] = [0, 1].map(|_| reader(cfg.clone(), &["K1ABC", "SP9XYZ"]));
            let sound = match by_hand {
                true => audio_by_hand("CQ DE K1ABC K", 0.05),
                false => audio("CQ DE K1ABC K", 0.05),
            };
            let desk = Arc::new(Desk::default());
            let order = order(&here, &sound, "CQ DE K1", other_hz);
            assert!(Desk::ask(&desk, &here, &order).is_none(), "closed at first");
            desk.set_open(true);
            let asked = Desk::ask(&desk, &here, &order).unwrap();
            assert!(matches!(asked.answer(), Answer::Open) && desk.waiting() == 1);
            let answer = there.answer(&desk.take().unwrap());
            assert!(desk.take().is_none());
            assert!(desk.answer(answer.clone()) && !desk.answer(answer));
            let far = made(asked.answer()).unwrap();
            assert_eq!(Some(&far), here.make(&order).as_ref());
            assert!(far.text.contains("K1ABC") && desk.waiting() == 0, "{far:?}");
            // it may be asked for again, and it is forgotten when nobody waits for it
            assert!(made(asked.answer()).is_some());
            drop(asked);
            assert!(desk.orders().asked.is_empty());
        }
    }

    #[test]
    fn an_order_carries_what_the_part_before_has_told() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let sound = audio("K1ABC", 0.05);
        let (wpm, class) = (24.5, 3);
        for station in [None, Some(Station { wpm, class })] {
            let mut order = order(&r, &sound, "K1ABC", None);
            order.station = station;
            let bytes = order.to_bytes(&r);
            assert_eq!(Order::from_bytes(In(&bytes), &r).unwrap().station, station);
        }
    }

    #[test]
    fn a_sound_of_two_stations_is_read_in_the_same_way_elsewhere() {
        let [here, there] = [0, 1].map(|_| reader(SecondConfig::default(), &["K1ABC", "SP9XYZ"]));
        let ours = audio("CQ DE K1ABC K1ABC K", 0.01);
        let (key, _) = keyed("TEST UR 5NN QTH LONDON NAME JOHN", 21);
        let other = cw_testkit::tone(622.0, 0.08, ours.len());
        let both = ours.iter().zip(other).enumerate();
        let both: Vec<f32> = both
            .map(|(i, (x, y))| x + if key[i / 16] { y } else { 0.0 })
            .collect();
        for apart_hz in [None, Some([600.0, 622.0])] {
            let mut order = order(&here, &both, "CQ DE K1", None);
            (order.tuned_hz, order.apart_hz) = (601.0, apart_hz);
            order.one_station = Some([20, both.len() / 128]);
            let bytes = order.to_bytes(&here);
            let known = Order::from_bytes(In(&bytes), &there).unwrap();
            assert_eq!((known.tuned_hz, known.apart_hz), (601.0, apart_hz));
            let far = made(reading_from(&there.answer(&[&[0; 8], &bytes[..]].concat())));
            assert_eq!(far, here.make(&order));
            let far = far.unwrap();
            assert_eq!(far.text, "CQ DE K1ABC K1ABC K");
            let [ours, other] = far.apart_hz.unwrap();
            assert!((ours - 600.0).abs() < 0.5 && (other - 622.0).abs() < 0.5);
        }
    }

    #[test]
    fn what_cannot_be_read_is_an_answer_too() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let sound = audio("K1ABC", 0.05);
        // a tone out of the range of the sound
        let mut order = order(&r, &sound, "K1ABC", None);
        order.tone_hz = 9000.0;
        let asked = Desk::ask(&desk, &r, &order).unwrap();
        desk.answer(r.answer(&desk.take().unwrap()));
        assert!(made(asked.answer()).is_none());
        assert!(r.make(&order).is_none());
    }

    #[test]
    fn an_order_of_another_reader_or_a_broken_one_is_refused() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let sound = audio("K1ABC", 0.05);
        let order = order(&r, &sound, "K1ABC", None);
        let ask = || {
            let asked = Desk::ask(&desk, &r, &order).unwrap();
            (asked, desk.take().unwrap())
        };
        let refused = |answer: Vec<u8>, asked: Asked| {
            !desk.answer(answer) && matches!(asked.answer(), Answer::Refused)
        };
        let calls = reader(SecondConfig::default(), &["K1ABD"]);
        let by_hand = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let talk = reader(SecondConfig::default(), &["K1ABC"])
            .with_talk(Arc::new(CharTable::every_letter()), Arc::default());
        let setting = SecondConfig {
            sure_loss: 77.0,
            ..SecondConfig::default()
        };
        let others = [by_hand, setting].map(|cfg| reader(cfg, &["K1ABC"]));
        for other in others.into_iter().chain([calls, talk]) {
            let (asked, bytes) = ask();
            assert!(refused(other.answer(&bytes), asked));
        }
        // cut anywhere, or with something behind it
        let (asked, bytes) = ask();
        for n in (8..bytes.len()).step_by(997) {
            assert_eq!(r.answer(&bytes[..n])[8..], [REFUSED]);
        }
        assert_eq!(r.answer(&[&bytes[..], &[0]].concat())[8..], [REFUSED]);
        assert_eq!(r.answer(&[]).len(), 9, "not even a number");
        // the answer is broken
        let mut answer = r.answer(&bytes);
        answer.pop();
        assert!(refused(answer, asked));
        let (asked, bytes) = ask();
        let mut answer = r.answer(&bytes);
        answer[8] = 77;
        assert!(refused(answer, asked));
    }

    #[test]
    fn a_reader_that_knows_foreign_conversations_answers_for_both() {
        let model = |text: &str| {
            let mut counts = cw_lang::NgramModel::new();
            for _ in 0..50 {
                counts.train(&encode(text).unwrap());
            }
            Arc::new(CharTable::witten_bell(&counts, 0.05).unwrap())
        };
        let talk = || {
            let r = reader(SecondConfig::default(), &["K1ABC"]);
            r.with_talk(model("THE WEATHER IS NICE"), Arc::default())
        };
        let (here, there) = (talk(), talk());
        assert!(here.learn_foreign(model("DZIEN DOBRY")).unwrap());
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let sound = audio("K1ABC", 0.05);
        let foreign = here.for_foreign().unwrap();
        let orders = [&here, foreign].map(|r| order(r, &sound, "K1ABC", None));
        let ask = |i: usize| {
            let asked = Desk::ask(&desk, [&here, foreign][i], &orders[i]).unwrap();
            (asked, desk.take().unwrap())
        };
        // the other one has not learnt them yet: it reads English, and what is foreign is made here
        let (asked, bytes) = ask(0);
        assert!(desk.answer(there.answer(&bytes)) && made(asked.answer()) == here.make(&orders[0]));
        let (asked, bytes) = ask(1);
        assert!(!desk.answer(there.answer(&bytes)) && matches!(asked.answer(), Answer::Refused));
        // now it has
        assert!(there.learn_foreign(model("DZIEN DOBRY")).unwrap());
        for (i, r) in [&here, foreign].into_iter().enumerate() {
            let (asked, bytes) = ask(i);
            assert!(desk.answer(there.answer(&bytes)));
            assert_eq!(made(asked.answer()), r.make(&orders[i]));
        }
        assert!(
            here.make(&orders[0]) != foreign.make(&orders[1]),
            "two models"
        );
    }

    #[test]
    fn an_order_carries_the_callsigns_beside_the_list() {
        let calls = ["K1ABC", "SP9XYG"];
        let [here, there] = [0, 1].map(|_| reader(SecondConfig::default(), &calls));
        let sound = audio("DE SP9XYZ K", 0.3);
        let words = |w: &[&str]| -> Vec<Vec<u8>> { w.iter().map(|w| encode(w).unwrap()).collect() };
        let node = here.calls.node_of(&encode("K1ABC").unwrap()).unwrap();
        // the order with these callsigns beside the list, each counting so much
        let order_with = |beside: &[Vec<u8>], each: Vec<f64>, more: u32| {
            let tree = here.beside(beside);
            let mut order = order(&here, &sound, "DE SP9XY", None);
            let chances = tree.chances(&here.calls, [(more, 2.0)], each);
            order.chances = Some(Cow::Owned(chances));
            order
        };
        let two = words(&["SP9XYZ", "DL2XYZ/P"]);
        let order = order_with(&two, vec![0.5, 40.0], node);
        let bytes = order.to_bytes(&here);
        let back = Order::from_bytes(In(&bytes), &there).unwrap();
        let (got, each) = back.chances.as_deref().unwrap().beside().unwrap();
        let (want, sent) = order.chances.as_deref().unwrap().beside().unwrap();
        assert_eq!((got.calls(), each), (want.calls(), sent));
        assert_eq!(back.chances.as_deref().unwrap().more(), [(node, 2.0)]);
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let asked = Desk::ask(&desk, &here, &order).unwrap();
        assert!(desk.answer(there.answer(&desk.take().unwrap())));
        assert_eq!(made(asked.answer()), here.make(&order));
        // a node that the list does not have is left out
        assert!(here
            .make(&order_with(&two, vec![1.0, 1.0], u32::MAX - 1))
            .is_some());

        let refused = |bytes: &[u8]| Order::from_bytes(In(bytes), &there).is_none();
        let order_bytes =
            |beside: &[Vec<u8>], each: Vec<f64>| order_with(beside, each, node).to_bytes(&here);
        let names = ["K1A", "N2B", "W3C", "G4D", "F5E", "I6F", "K7G"];
        let many = |n: usize| order_bytes(&words(&names[..n]), vec![1.0; n]);
        assert!(!refused(&many(GIVEN_CALLS)) && refused(&many(GIVEN_CALLS + 1)));
        let long = |n: usize| order_bytes(&[vec![encode("E").unwrap()[0]; n]], vec![1.0]);
        assert!(!refused(&long(OWN_SIGNS)) && refused(&long(OWN_SIGNS + 1)) && refused(&long(0)));
        assert!(refused(&order_bytes(&[vec![SPACE]], vec![1.0])));
        assert!(refused(&order_bytes(&[vec![200]], vec![1.0])));
        for each in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(
                refused(&order_bytes(&words(&["SP9XYZ"]), vec![each])),
                "{each}"
            );
        }
        // out of order
        let both = words(&["N2BBB", "W3CCC"]);
        let mut swapped = order_bytes(&both, vec![1.0, 1.0]);
        let at = |x: &[u8], w: &[u8]| x.windows(w.len()).position(|y| y == w).unwrap();
        let (a, b) = (at(&swapped, &both[0]), at(&swapped, &both[1]));
        swapped[a..a + 5].copy_from_slice(&both[1]);
        swapped[b..b + 5].copy_from_slice(&both[0]);
        assert!(refused(&swapped));
    }

    #[test]
    fn a_closed_desk_gives_the_orders_back() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let sound = audio("K1ABC", 0.05);
        let order = order(&r, &sound, "K1ABC", None);
        let [first, second, third] = [0, 1, 2].map(|_| Desk::ask(&desk, &r, &order).unwrap());
        let sent = desk.take().unwrap();
        // one that nobody waits for is not even sent, and its answer is dropped
        drop(second);
        let last = desk.take().unwrap();
        assert!(desk.take().is_none());
        drop(third);
        desk.answer(r.answer(&last));
        assert!(desk.orders().asked.len() == 1 && desk.waiting() == 1);
        desk.set_open(false);
        assert!(matches!(first.answer(), Answer::Refused));
        // an answer that was under way still counts, the first one
        desk.answer(r.answer(&sent));
        desk.answer(vec![0; 9]);
        assert!(made(first.answer()).is_some());
    }
}
