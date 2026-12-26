//! "Replay of the DX" on the page (FUNC5.4): the films of a session as the page gets them. The work is done by `cw_engine::replay`.

use cw_engine::replay::{FilmDesk, FilmSound};
use cw_engine::EngineEvent;
use cw_lang::replay::Script;
use cw_lang::txgate::TxGate;
use cw_lang::wf_letters::Stamp;
use cw_lang::CallBook;
use serde::Serialize;
use std::collections::BTreeMap;

/// A film with its sound, as the page gets it.
#[derive(Clone, Debug, PartialEq)]
pub struct Film {
    /// `{"script":…,"cuts":[…],"me":"SP9XYZ"}`.
    pub json: String,
    /// The sound of the pieces of the script, one after another, at 8 kHz.
    pub sound: Vec<i16>,
}

/// Collects the sound, the letters and the hits of a session.
pub struct Replay {
    stamp: Option<Stamp>,
    desk: FilmDesk,
    sound: FilmSound,
}

impl Replay {
    /// Of a session whose input has the rate `rate` and whose decoder stamps its letters so (`None`: no films).
    pub fn new(rate: u32, stamp: Option<Stamp>) -> Self {
        Replay {
            stamp,
            desk: FilmDesk::new(),
            sound: FilmSound::new(rate, 0.0),
        }
    }

    /// The operator's callsign (empty: nothing is kept), from now on; gives the films of the contacts with the one before.
    pub fn set_call(
        &mut self,
        call: &str,
        book: Option<&CallBook>,
        now_s: f64,
        tx: &TxGate,
    ) -> Vec<Film> {
        let made = match self.desk.changes(call, self.stamp) {
            true => self.finish(now_s, tx),
            false => Vec::new(),
        };
        if self.desk.configure(call, self.stamp, book) {
            self.sound.restart(self.desk.is_on());
        }
        made
    }

    /// A block of the session's input.
    pub fn audio(&mut self, audio: &[f32]) {
        self.sound.push(audio);
    }

    /// An event of the engine; `freqs` holds the tones of the channels.
    pub fn event(&mut self, e: &EngineEvent, freqs: &BTreeMap<u32, f64>) {
        self.desk
            .event(e, |c| freqs.get(&c).copied().unwrap_or(0.0));
    }

    /// The clock of the stream; gives the films of the contacts that are over, each once.
    pub fn tick(&mut self, now_s: f64, tx: &TxGate, freqs: &BTreeMap<u32, f64>) -> Vec<Film> {
        let hz = |c| freqs.get(&c).copied().unwrap_or(0.0);
        let made = self.desk.tick(now_s, self.sound.oldest_s(), tx, hz);
        made.iter().filter_map(|s| self.film(s)).collect()
    }

    /// The stream has ended: the films not given out yet, also of a contact that was still going on.
    pub fn finish(&mut self, now_s: f64, tx: &TxGate) -> Vec<Film> {
        let made = self.desk.finish(now_s, self.sound.oldest_s(), tx);
        made.iter().filter_map(|s| self.film(s)).collect()
    }

    /// The film of the latest contact as it is now, also while it is going on.
    pub fn latest(&self, now_s: f64, tx: &TxGate) -> Option<Film> {
        self.film(&self.desk.latest(now_s, self.sound.oldest_s(), tx)?)
    }

    fn film(&self, script: &Script) -> Option<Film> {
        #[derive(Serialize)]
        struct Out<'a> {
            script: &'a Script,
            cuts: Vec<f64>,
            me: &'a str,
        }
        let sound = self.sound.cut(script)?;
        let cuts = script.cuts();
        let json = serde_json::to_string(&Out {
            script,
            cuts,
            me: self.desk.call(),
        })
        .ok()?;
        Some(Film { json, sound })
    }
}
