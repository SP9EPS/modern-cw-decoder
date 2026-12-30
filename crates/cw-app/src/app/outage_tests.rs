//! What stands on the list of callsigns, on the cards, in the spots and in what goes to the logger when the SDR receiver goes away in the middle of a callsign
//! (T44.43). The sound comes as frames of a device that is lost and opened again, through [`cw_sdr::Receiver`] and [`cw_sdr::rx::SdrAudioSource`].

use super::*;
use crate::models::ModeChoice;
use crate::workspace::Workspace;
use cw_engine::text_sink::{write_event, AsciiLineSink};
use cw_engine::{AudioSource, Engine};
use cw_sdr::rx::{SdrAudioSource, AUDIO_RATE, WINDOW_CENTER_HZ};
use cw_sdr::{DeviceError, DeviceInfo, Frame, IqDevice, Receiver, ReceiverConfig, Settings as Sdr};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

const DIAL: f64 = 7_010_000.0;

/// How the receiver goes away in the middle of the sound.
#[derive(Clone, Copy, PartialEq)]
enum Away {
    /// It is lost and opened again.
    Back,
    /// It says how many frames it has lost.
    Gap,
    /// The same, and then it says nothing for so long that it counts as not responding: a stall of a real receiver.
    Stall,
}

/// A receiver that hears `sound` (8 kHz, as a radio on [`DIAL`] would sound) up to `end`; there it is lost, or it goes on at `then`.
struct Hears {
    sound: Arc<Vec<f32>>,
    next: usize,
    end: usize,
    then: Option<usize>,
    last: bool,
    /// Whether the lost frames are followed by a silence, and how many reads of it are still to come.
    stalls: bool,
    silent: u32,
}

impl IqDevice for Hears {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: "a sound".into(),
            sample_rates: vec![AUDIO_RATE],
            center_range_hz: (0.0, 30e6),
        }
    }
    fn start(&mut self, settings: &Sdr) -> Result<Sdr, DeviceError> {
        Ok(settings.clone())
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        if self.silent > 0 {
            self.silent -= 1;
            return Err(DeviceError::Timeout);
        }
        if self.next >= self.end {
            if let Some(then) = self.then.take() {
                let lost = Some((then - self.next) as u64);
                (self.next, self.end) = (then, self.sound.len());
                if self.stalls {
                    self.silent = cw_sdr::TIMEOUT_LIMIT + 5;
                }
                return Err(DeviceError::Overflow { lost });
            }
            return Err(match self.last {
                true => DeviceError::EndOfStream,
                false => DeviceError::Disconnected,
            });
        }
        let n = out.len().min(self.end - self.next);
        for f in &mut out[..n] {
            // the middle of the audio window at 0 Hz: a multiplication by (-j)^n, and the filter of the window takes away the mirror image
            let x = 2.0 * self.sound[self.next];
            *f = [(x, 0.0), (0.0, -x), (-x, 0.0), (0.0, x)][self.next % 4];
            self.next += 1;
        }
        Ok(n)
    }
    fn apply(&mut self, _: &cw_sdr::Command) -> Result<Sdr, DeviceError> {
        Err(DeviceError::Refused("a sound".into()))
    }
    fn stop(&mut self) {}
}

/// The sound of the receiver, which is away from second `at` for `away` seconds.
fn receiver(sound: &Arc<Vec<f32>>, way: Away, at: f64, away: f64) -> SdrAudioSource {
    let place = |t: f64| ((t * f64::from(AUDIO_RATE)) as usize).min(sound.len());
    let (gone, back) = (place(at), place(at + away));
    let sound = Arc::clone(sound);
    let mut opened = 0;
    let factory: cw_sdr::DeviceFactory = Box::new(move || {
        opened += 1;
        let (next, end, then, last) = match (way, opened) {
            // (an outage after the end of the sound is none)
            _ if gone >= sound.len() => (0, gone, None, true),
            (Away::Gap | Away::Stall, _) => (0, gone, Some(back), true),
            (Away::Back, 1) => (0, gone, None, false),
            _ => (back, sound.len(), None, true),
        };
        Ok(Box::new(Hears {
            sound: Arc::clone(&sound),
            next,
            end,
            then,
            last,
            stalls: way == Away::Stall,
            silent: 0,
        }))
    });
    let settings = Sdr {
        center_hz: DIAL + WINDOW_CENTER_HZ,
        sample_rate: AUDIO_RATE,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let cfg = ReceiverConfig {
        reconnect_min: Duration::from_millis(1),
        reconnect_max: Duration::from_millis(1),
        lossless: true,
        ..ReceiverConfig::default()
    };
    let rx = Receiver::spawn(factory, settings, cfg).unwrap();
    SdrAudioSource::new(rx, DIAL, true).unwrap()
}

/// The window with an engine of its settings, without waiting: the calls of `cw_engine::worker` and of a frame.
struct Run {
    engine: Engine,
    app: CwApp,
    status_s: f64,
    spots: cw_spots::feed::SpotsFeed,
    sink: AsciiLineSink,
    tnc: Vec<u8>,
    list: BTreeSet<String>,
    cards: BTreeSet<String>,
    spotted: BTreeSet<String>,
    /// Channel, time and text of the first reading.
    chars: Vec<(u32, f64, String)>,
    finals: String,
    /// The same of every channel, `|` where a word is cut.
    final_chars: Vec<(u32, f64, String)>,
    /// The holes the receiver told of: the first sample after each and the seconds of silence that it begins with.
    holes: Vec<(usize, f64)>,
    /// Every event, for a comparison.
    tape: Vec<String>,
}

impl Run {
    fn new(area: &str, mode: &str) -> Run {
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.switch_workspace(match area {
            "contest" => Workspace::Contest,
            _ => Workspace::Ragchew,
        });
        let mut app = CwApp::with_settings(s, PathBuf::from("/nonexistent/s.json"));
        app.extra.my_call = "SP9XYZ".into();
        app.mode = match mode {
            "many" => ModeChoice::Multi,
            _ => ModeChoice::Single,
        };
        let mut cfg = app.engine_config(AUDIO_RATE);
        // the readings do not depend on the load of the computer
        if let Some(second) = cfg.context.as_mut().and_then(|c| c.second.as_mut()) {
            second.at_once = 0;
        }
        let mut sink = AsciiLineSink::new();
        sink.hold_words(true);
        Run {
            engine: Engine::new(cfg).unwrap(),
            app,
            status_s: 0.5,
            spots: cw_spots::feed::SpotsFeed::new("SP9XYZ-#", 1.8e9),
            sink,
            tnc: Vec::new(),
            list: BTreeSet::new(),
            cards: BTreeSet::new(),
            spotted: BTreeSet::new(),
            chars: Vec::new(),
            finals: String::new(),
            final_chars: Vec::new(),
            holes: Vec::new(),
            tape: Vec::new(),
        }
    }

    fn take(&mut self, ev: &mut Vec<EngineEvent>) {
        self.app.drain_events();
        let state = cw_rig::RigState {
            freq_hz: DIAL + 600.0,
            mode: cw_rig::RigMode::Cw,
            ptt: None,
        };
        let conv = cw_rig::Convention {
            display: cw_rig::DisplayKind::Signal,
            pitch_hz: 600.0,
        };
        for e in ev.drain(..) {
            if !matches!(e, EngineEvent::Spectrum { .. }) {
                self.tape.push(format!("{e:?}"));
            }
            let text = |c: &cw_core::decoder::DecodedChar| {
                cw_core::token::token_str(c.token).unwrap_or("?")
            };
            match &e {
                EngineEvent::Char { channel, ch } => {
                    self.chars.push((*channel, ch.time_s, text(ch).to_string()));
                }
                EngineEvent::FinalText { channel, chars, .. } => {
                    let letters = chars.iter().filter(|c| !c.is_word_cut());
                    self.finals.extend(letters.map(text));
                    let marked = |c: &cw_core::decoder::DecodedChar| {
                        (
                            *channel,
                            c.time_s,
                            if c.is_word_cut() { "|" } else { text(c) }.to_string(),
                        )
                    };
                    self.final_chars.extend(chars.iter().map(marked));
                }
                _ => {}
            }
            write_event(&mut self.sink, &e, &mut self.tnc).unwrap();
            if let EngineEvent::Status {
                stream_time_s,
                ref channels,
                ..
            } = e
            {
                // as `TncLink::event` of the program does
                self.sink.set_speed(channels.iter().find_map(|c| c.wpm));
                cw_engine::text_sink::write_tick(&mut self.sink, stream_time_s, &mut self.tnc)
                    .unwrap();
            }
            let map = cw_spots::feed::RfMap {
                state: &state,
                conv: &conv,
            };
            let fed = self.app.state.shifted_for_feed(&e);
            let fed = self.spots.event(&fed, Some(&map), |_| false);
            self.spotted.extend(fed.into_iter().map(|f| f.line.call));
            let status = matches!(e, EngineEvent::Status { .. });
            self.app.apply_event(e);
            if status {
                self.look();
            }
        }
        let calls = &self.app.state.calls;
        self.list.extend(calls.iter().map(|c| c.text.clone()));
    }

    /// The callsigns on the cards: the exchange card (of every channel), the notes of the contact and the Radar with "Next stations".
    fn look(&mut self) {
        self.app.sync_exchange();
        let s = &self.app.state;
        let cards = s.exch.channel_cards(None).into_iter().map(|c| c.areas);
        for a in cards.chain([self.app.exchange_areas()]) {
            for area in [a.run, a.caller] {
                self.cards.extend(area.call);
                self.cards.extend(area.to);
            }
        }
        let rows = s.radar.rows(s.stream_time_s, true);
        self.cards
            .extend(rows.into_iter().filter_map(|r| Some(r.call?.text)));
        let notes = s.notes.view();
        let call = notes.text(cw_lang::qsonotes::NoteField::TheirCall);
        self.cards.insert(call.to_string());
        self.cards.remove("");
    }

    fn hear(&mut self, sound: &[f32]) {
        let mut ev = Vec::new();
        self.engine.push_audio(sound, &mut ev);
        self.engine.settle_context(&mut ev);
        let t = self.engine.stream_time_s();
        if t >= self.status_s {
            self.status_s += 0.5;
            ev.push(EngineEvent::Status {
                stream_time_s: t,
                channels: self.engine.channels_shown(),
                recording_s: None,
                input_peak_dbfs: -20.0,
            });
        }
        self.take(&mut ev);
    }

    /// Everything the receiver brings, read as the program reads it: through the wrappers of a live input ([`CwApp::wrap_live`]). Returns the sound.
    fn receive(&mut self, src: SdrAudioSource) -> Vec<f32> {
        let (tap, _monitor) = rtrb::RingBuffer::<f32>::new(1);
        let mut src = self.app.wrap_live(Box::new(src), tap, AUDIO_RATE);
        let (mut all, mut buf) = (Vec::new(), vec![0.0; 800]);
        while !src.is_finished() {
            let n = src.read(&mut buf);
            if let Some(filled_s) = src.take_hole() {
                self.engine.sound_hole(filled_s);
                self.holes.push((all.len(), filled_s));
            }
            if n == 0 {
                std::thread::sleep(Duration::from_micros(200));
                continue;
            }
            all.extend_from_slice(&buf[..n]);
            self.hear(&buf[..n]);
        }
        all
    }
}

/// An outage of the receiver reaches the engine of the program: the wrappers of a live input hand it on, once and at its place (T44.43b).
#[test]
fn the_wrappers_of_a_live_input_hand_on_an_outage() {
    let sound = Arc::new(vec![0.0; 4 * AUDIO_RATE as usize]);
    let read = |src: &mut dyn AudioSource| {
        let (mut heard, mut holes, mut buf) = (0, Vec::new(), vec![0.0; 800]);
        while !src.is_finished() {
            let n = src.read(&mut buf);
            holes.extend(src.take_hole().map(|filled_s| (heard, filled_s)));
            assert!(!src.take_discontinuity());
            if n == 0 {
                std::thread::sleep(Duration::from_micros(200));
            }
            heard += n;
        }
        holes
    };
    let plain = read(&mut receiver(&sound, Away::Gap, 2.0, 0.5));
    assert_eq!(plain.len(), 1, "{plain:?}");
    let mut app = Run::new("contest", "one").app;
    let (tap, _monitor) = rtrb::RingBuffer::<f32>::new(1);
    let source = receiver(&sound, Away::Gap, 2.0, 0.5);
    let mut wrapped = app.wrap_live(Box::new(source), tap, AUDIO_RATE);
    assert_eq!(read(wrapped.as_mut()), plain);
    // a stall after the lost frames: the return tops the silence up to 3 s, and the two pieces touch (T44.43c)
    let (tap, _monitor) = rtrb::RingBuffer::<f32>::new(1);
    let source = receiver(&sound, Away::Stall, 2.0, 0.5);
    let mut wrapped = app.wrap_live(Box::new(source), tap, AUDIO_RATE);
    let stalled = read(wrapped.as_mut());
    assert_eq!(stalled.len(), 2, "{stalled:?}");
    assert_eq!((stalled[0], stalled[1].1), (plain[0], 2.5));
    assert_eq!(stalled[1].0, stalled[0].0 + 4_000);
}

/// The plans of `docs/results/t4443/scenes.py`: `OUT_PLANS=DIR` with the sounds and plans.json, one line of JSON for each to `OUT_LINES`. `OUT_PAGE=1`: DIR/page
/// gets what the bridge would send for each. `OUT_STRAIGHT=1`: the sounds of the plans without their outage. `OUT_AFTER_DB=N`: the sound after the return N dB stronger. `OUT_SOUND=1`: only what the source hands out. `OUT_WHOLE=1`: the sounds without an outage, and only a digest of all events with what went to the logger.
#[test]
#[ignore = "a measurement (release): run it alone with --ignored --nocapture"]
fn outages_of_the_plans() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let dir = PathBuf::from(std::env::var("OUT_PLANS").unwrap());
    let on = |name: &str| std::env::var(name).is_ok();
    let (page, whole) = (on("OUT_PAGE"), on("OUT_WHOLE"));
    let plans: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plans.json")).unwrap()).unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let lines = std::sync::Mutex::new(vec![String::new(); plans.len()]);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(p) = plans.get(k) else { break };
                let s = |name: &str| p[name].as_str().unwrap();
                let f = |name: &str| p[name].as_f64().unwrap();
                let (mut sound, rate) = read_wav(&dir.join(format!("{}.wav", s("wav")))).unwrap();
                assert_eq!(rate, AUDIO_RATE);
                sound.truncate((f("end") * 8000.0) as usize);
                // T44.46c, N9: everything after the return so many dB stronger (or weaker)
                if let Ok(db) = std::env::var("OUT_AFTER_DB") {
                    let gain = 10f32.powf(db.parse::<f32>().unwrap() / 20.0);
                    let back = ((f("at") + f("away")) * f64::from(AUDIO_RATE)) as usize;
                    sound.iter_mut().skip(back).for_each(|x| *x *= gain);
                }
                let sound = Arc::new(sound);
                let mut run = Run::new(s("area"), s("mode"));
                let line = if whole {
                    sound.chunks(800).for_each(|b| run.hear(b));
                    cw_engine::text_sink::finish_line(&mut run.sink, &mut run.tnc).unwrap();
                    let tnc = String::from_utf8(run.tnc.clone()).unwrap();
                    use std::hash::{Hash, Hasher};
                    let mut h = std::hash::DefaultHasher::new();
                    // (the channels are read at once, so the order of their events in one block is not always the same)
                    run.tape.sort_unstable();
                    run.tape.hash(&mut h);
                    serde_json::json!({"wav": s("wav"), "events": run.tape.len(), "digest": format!("{:016x}", h.finish()), "tnc": tnc})
                } else {
                    let way = match s("set") {
                        "long-gap" => Away::Gap,
                        "stall" => Away::Stall,
                        _ => Away::Back,
                    };
                    let at = if on("OUT_STRAIGHT") { f("end") + 1.0 } else { f("at") };
                    let src = receiver(&sound, way, at, f("away"));
                    let handle = src.handle().clone();
                    // T44.46d: the sound alone, without engine and window
                    if on("OUT_SOUND") {
                        let line = only_sound(s("wav"), src);
                        lines.lock().unwrap()[k] = line.to_string();
                        continue;
                    }
                    let heard = run.receive(src);
                    if page {
                        let to = dir.join("page");
                        std::fs::create_dir_all(&to).unwrap();
                        let pcm = heard.iter().flat_map(|x| {
                            ((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()
                        });
                        let pcm: Vec<u8> = pcm.collect();
                        std::fs::write(to.join(format!("{}.pcm", s("wav"))), pcm).unwrap();
                        let clock = handle.clock_after(0);
                        let clock: Vec<_> =
                            clock.iter().map(|c| (c.audio_index, c.unix_s)).collect();
                        let about = serde_json::json!({"clock": clock, "holes": run.holes}).to_string();
                        std::fs::write(to.join(format!("{}.json", s("wav"))), about).unwrap();
                    }
                    let list: Vec<_> = run.app.state.calls.iter().map(|c| c.text.clone()).collect();
                    let tnc = String::from_utf8(run.tnc.clone()).unwrap();
                    serde_json::json!({"wav": s("wav"), "list": list, "listed": run.list, "cards": run.cards, "spots": run.spotted,
                        "tnc": if s("mode") == "one" { tnc.as_str() } else { "" }, "chars": run.chars, "final": run.finals, "final_chars": run.final_chars})
                };
                lines.lock().unwrap()[k] = line.to_string();
            });
        }
    });
    let text = lines.into_inner().unwrap().join("\n") + "\n";
    std::fs::write(std::env::var("OUT_LINES").unwrap(), text).unwrap();
}

/// What the source hands out: a digest of every sample, the holes, the places of the clock and the changes of the axis (`OUT_SOUND=1`).
fn only_sound(wav: &str, mut src: SdrAudioSource) -> serde_json::Value {
    use cw_engine::AudioSource;
    use std::hash::{Hash, Hasher};
    let handle = src.handle().clone();
    let (mut digest, mut n) = (std::hash::DefaultHasher::new(), 0usize);
    let mut holes: Vec<(usize, f64)> = Vec::new();
    let mut buf = [0.0f32; 1024];
    let t0 = std::time::Instant::now();
    while !src.is_finished() && t0.elapsed() < Duration::from_secs(60) {
        let got = src.read(&mut buf);
        if let Some(filled) = src.take_hole() {
            // two holes at one place are one for the engine; a read may give them as one or as two
            match holes.last_mut() {
                Some(h) if h.0 == n => h.1 = h.1.max(filled),
                _ => holes.push((n, filled)),
            }
        }
        if got == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        buf[..got]
            .iter()
            .for_each(|x| x.to_bits().hash(&mut digest));
        n += got;
    }
    assert!(src.is_finished(), "{wav}");
    let clock: Vec<_> = handle
        .clock_after(0)
        .iter()
        .map(|c| c.audio_index)
        .collect();
    let axis: Vec<_> = handle
        .axis_log()
        .iter()
        .map(|a| (a.audio_index, a.dial_hz))
        .collect();
    serde_json::json!({"wav": wav, "sound": format!("{:016x}", digest.finish()), "len": n, "holes": holes, "clock": clock, "axis": axis})
}
