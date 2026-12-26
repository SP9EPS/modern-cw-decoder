//! Scenes of a contact from the simulator, read by the default model: for the test of the film (`tests/replay_scenes.rs`) and for the
//! trial films (`examples/film_scenes.rs`).

use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, token_str};
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::owncall::{OwnCallConfig, OwnCallHit, OwnCallMatcher};
use cw_lang::replay::{Recorder, Script};
use cw_lang::txgate::{TxGate, TxSource};
use cw_lang::wf_letters::Stamp;
use cw_sim::fading::Fading;
use cw_sim::keying::{key_text, Fist, Mark};
use cw_sim::render::render;
use cw_sim::rx::{RxFilter, RxParams};
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;

/// The own callsign of the scenes.
pub const ME: &str = "SP9QSO";
/// The tone of the DX, Hz.
pub const DX_HZ: f64 = 600.0;
/// The speed of the DX, WPM.
pub const WPM: f64 = 26.0;

/// One over: who (tone, level against the DX in dB, speed), what and when.
#[derive(Clone, Copy)]
pub struct Sent {
    pub text: &'static str,
    pub hz: f64,
    pub db: f64,
    pub wpm: f64,
    pub t0: f64,
}

pub fn dx(text: &'static str, t0: f64) -> Sent {
    Sent {
        text,
        hz: DX_HZ,
        db: 0.0,
        wpm: WPM,
        t0,
    }
}

pub struct Scene {
    pub name: &'static str,
    pub sent: Vec<Sent>,
    /// The operator's transmissions: the receiver is muted by `mute_db`.
    pub tx: Vec<(f64, f64)>,
    /// `f64::NEG_INFINITY` is digital silence, after which the decoder misreads the first letters for some seconds (T68.1): no
    /// callsign, no film. The scenes keep a rest of the noise; `digital_silence_probe` measures the other case.
    pub mute_db: f64,
    /// Stretches in which the signal is lost.
    pub lost: Vec<(f64, f64)>,
    pub multi: bool,
    /// The receiver's filter: its middle and its width, Hz.
    pub filter: Option<(f64, f64)>,
    pub len_s: f64,
}

/// The marks of an over and of each of its characters, stream seconds.
pub fn keyed(s: &Sent) -> (Vec<Mark>, Vec<(u8, f64, f64)>) {
    let k = key_text(
        &encode_lossy(s.text),
        &Fist::machine(s.wpm),
        &mut Rng::from_seed(1),
    );
    let marks = k.marks.iter().map(|m| Mark {
        t_on: m.t_on + s.t0,
        t_off: m.t_off + s.t0,
    });
    let chars = k
        .chars
        .iter()
        .filter(|c| c.token != cw_core::token::SPACE)
        .map(|c| (c.token, c.t_start + s.t0, c.t_end + s.t0));
    (marks.collect(), chars.collect())
}

pub fn sound(scene: &Scene) -> Vec<f32> {
    let station = |s: &Sent| Station {
        text: s.text.into(),
        fist: Fist::machine(s.wpm),
        tx: TxParams::clean(s.hz),
        fading: Fading::None,
    };
    let first = &scene.sent[0];
    let (mut audio, _) = render(&Scenario {
        seed: 5101,
        lead_in_s: first.t0,
        lead_out_s: 0.0,
        min_content_s: scene.len_s - first.t0,
        primary: station(first),
        callsigns: vec![],
        snr_db: 15.0,
        qrm: scene.sent[1..]
            .iter()
            .map(|s| QrmStation {
                station: station(s),
                rel_db: s.db,
                start_s: s.t0,
            })
            .collect(),
        qrn: vec![],
        carriers: vec![],
        rx: RxParams {
            filter: scene.filter.map(|(center_hz, width_hz)| RxFilter {
                center_hz,
                width_hz,
            }),
            ..RxParams::default()
        },
        tune_err_hz: 0.0,
        noise: Default::default(),
    });
    let gain = 10f64.powf(scene.mute_db / 20.0) as f32;
    let muted = scene.tx.iter().map(|x| (x, gain));
    for (&(a, b), g) in muted.chain(scene.lost.iter().map(|x| (x, 0.0))) {
        let at = |t: f64| ((t * 8000.0) as usize).min(audio.len());
        let (i, j) = (at(a), at(b));
        audio[i..j].iter_mut().for_each(|x| *x *= g);
    }
    audio
}

/// The films of a scene: the engine reads the sound, the matcher finds the callsign, the recorder is asked twice a second.
pub fn films(scene: &Scene) -> Vec<Script> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut engine = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: if scene.multi {
            Mode::Multi { max_channels: 8 }
        } else {
            Mode::Fixed { freq_hz: DX_HZ }
        },
        decoder: DecoderKind::Neural {
            model_dir: format!("{root}/models/cw-v1-s-v7").into(),
        },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut matcher = OwnCallMatcher::new(OwnCallConfig::with_call(ME), None).unwrap();
    let mut tx = TxGate::new();
    for &(a, b) in &scene.tx {
        tx.report(TxSource::Radio, a, true);
        tx.report(TxSource::Radio, b, false);
    }
    let mut rec = Recorder::new();
    let mut out = Vec::new();
    let mut text = String::new();
    let mut now = 0.0;
    for block in sound(scene).chunks(4000) {
        let mut events = Vec::new();
        engine.push_audio(block, &mut events);
        now += block.len() as f64 / 8000.0;
        let info = engine.channels();
        let mut hits: Vec<OwnCallHit> = Vec::new();
        for e in &events {
            match e {
                EngineEvent::ChannelOpened { channel, .. } => {
                    rec.on_opened(*channel, Stamp::AfterEnd);
                }
                EngineEvent::Char { channel, ch } => {
                    let at = info.iter().find(|c| c.channel == *channel);
                    rec.on_char(*channel, ch, at.map_or(DX_HZ, |c| c.freq_hz));
                    text.push_str(token_str(ch.token).unwrap_or(""));
                    hits.extend(matcher.push(*channel, ch));
                }
                EngineEvent::ChannelClosed { channel, .. } => {
                    hits.extend(matcher.channel_closed(*channel));
                    rec.on_closed(*channel);
                }
                _ => {}
            }
        }
        hits.extend(matcher.tick(now));
        for h in hits {
            let hz = info
                .iter()
                .find(|c| c.channel == h.channel)
                .map_or(DX_HZ, |c| c.freq_hz);
            rec.on_call(h, hz);
        }
        out.extend(rec.poll(ME, &tx, 0.0, now));
    }
    println!("{}: {} film(s), read: {text}", scene.name, out.len());
    out
}

pub fn scene(name: &'static str, sent: Vec<Sent>, tx: Vec<(f64, f64)>, len_s: f64) -> Scene {
    Scene {
        name,
        sent,
        tx,
        mute_db: -20.0,
        lost: vec![],
        multi: false,
        filter: None,
        len_s,
    }
}
