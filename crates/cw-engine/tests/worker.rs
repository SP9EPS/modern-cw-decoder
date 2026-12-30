#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Worker thread tests (T6.2).

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_engine::{
    AudioSource, Command, DecoderKind, Engine, EngineConfig, EngineEvent, Mode, Worker,
};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";

fn scenario() -> Scenario {
    Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT.into(),
            fist: Fist::machine(20.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 20.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

fn cfg() -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    }
}

/// A vector of samples handed out in blocks of `block` samples.
struct VecSource {
    data: Vec<f32>,
    pos: usize,
    block: usize,
    /// sleeps this long per read, to emulate a live source
    delay: Duration,
}

impl AudioSource for VecSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        std::thread::sleep(self.delay);
        let n = self.block.min(buf.len()).min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        n
    }
    fn is_finished(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

/// Hands out `hold_at` samples, then nothing (not finished) until `release` is set,
/// then the rest. Makes "a command arrives mid-stream" deterministic.
struct GatedSource {
    data: Vec<f32>,
    pos: usize,
    hold_at: usize,
    release: Arc<AtomicBool>,
}

impl AudioSource for GatedSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let limit = if self.release.load(Ordering::SeqCst) {
            self.data.len()
        } else {
            self.hold_at
        };
        let n = 800.min(buf.len()).min(limit.saturating_sub(self.pos));
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        n
    }
    fn is_finished(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

/// Starts a worker on a gated source holding after 3 s of audio.
fn gated() -> (Worker, Receiver<EngineEvent>, Arc<AtomicBool>) {
    gated_at(8000 * 3).0
}

/// Like [`gated`], holding after `hold_at` samples; also returns the audio.
fn gated_at(hold_at: usize) -> ((Worker, Receiver<EngineEvent>, Arc<AtomicBool>), Vec<f32>) {
    let (audio, _) = render(&scenario());
    let release = Arc::new(AtomicBool::new(false));
    let src = GatedSource {
        data: audio.clone(),
        pos: 0,
        hold_at,
        release: Arc::clone(&release),
    };
    let (w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    ((w, rx, release), audio)
}

/// Collects events until `pred` matches one (that event is included).
fn until(rx: &Receiver<EngineEvent>, pred: impl Fn(&EngineEvent) -> bool) -> Vec<EngineEvent> {
    let mut out = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("expected event did not arrive");
        let hit = pred(&e);
        out.push(e);
        if hit {
            return out;
        }
    }
}

/// Never delivers anything and never finishes.
struct Silent;

impl AudioSource for Silent {
    fn read(&mut self, _buf: &mut [f32]) -> usize {
        0
    }
    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

fn collect_until_closed(rx: &Receiver<EngineEvent>) -> Vec<EngineEvent> {
    // the channel closes (Err) when the thread ends and drops its sender
    rx.iter().collect()
}

fn chars(ev: &[EngineEvent]) -> Vec<DecodedChar> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn worker_text_equals_direct_engine() {
    let (audio, _) = render(&scenario());
    let mut e = Engine::new(cfg()).unwrap();
    let mut direct = Vec::new();
    e.push_audio(&audio, &mut direct);
    e.finish(&mut direct);
    let want = chars_to_string(&chars(&direct));
    assert!(want.contains("CQ TEST SP9ABC 5NN 14"), "{want}");

    let src = VecSource {
        data: audio,
        pos: 0,
        block: 1000,
        delay: Duration::ZERO,
    };
    let (_w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let ev = collect_until_closed(&rx);
    assert_eq!(chars_to_string(&chars(&ev)), want);
    assert!(ev
        .iter()
        .any(|e| matches!(e, EngineEvent::ChannelOpened { .. })));
    assert!(ev
        .iter()
        .any(|e| matches!(e, EngineEvent::ChannelClosed { .. })));
}

/// T44.42: an engine that was made on another thread gives the same events as one that `spawn` makes.
#[test]
fn an_engine_made_before_gives_the_same_events() {
    let (data, _) = render(&scenario());
    let source = || {
        Box::new(VecSource {
            data: data.clone(),
            pos: 0,
            block: 1000,
            delay: Duration::ZERO,
        })
    };
    // (the status tells how busy the thread is)
    let tape = |rx: &Receiver<EngineEvent>| -> Vec<String> {
        collect_until_closed(rx)
            .iter()
            .filter(|e| !matches!(e, EngineEvent::Status { .. }))
            .map(|e| format!("{e:?}"))
            .collect()
    };
    let made = std::thread::spawn(|| Engine::new(cfg()).unwrap());
    let (_a, a) = Worker::with_engine(made.join().unwrap(), cfg(), source()).unwrap();
    let (_b, b) = Worker::spawn(cfg(), source()).unwrap();
    let a = tape(&a);
    assert!(
        a.iter().any(|e| e.starts_with("Char")),
        "{} events",
        a.len()
    );
    assert_eq!(a, tape(&b));
}

#[test]
fn finished_source_ends_thread_and_stop_returns_at_once() {
    let src = VecSource {
        data: vec![0.0; 8000],
        pos: 0,
        block: 4096,
        delay: Duration::ZERO,
    };
    let (w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let _ = collect_until_closed(&rx); // returns only after the thread ended
    let t = Instant::now();
    w.stop();
    assert!(t.elapsed() < Duration::from_millis(200));
}

#[test]
fn stop_is_fast_with_a_silent_source() {
    let (w, _rx) = Worker::spawn(cfg(), Box::new(Silent)).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let t = Instant::now();
    w.stop();
    assert!(
        t.elapsed() < Duration::from_millis(200),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn set_mode_closes_and_reopens() {
    let (w, rx, release) = gated();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    w.send(Command::SetMode(Mode::Fixed { freq_hz: 900.0 }));
    ev.extend(until(
        &rx,
        |e| matches!(e, EngineEvent::ChannelOpened { freq_hz, .. } if *freq_hz == 900.0),
    ));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    let opened: Vec<f64> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened { freq_hz, .. } => Some(*freq_hz),
            _ => None,
        })
        .collect();
    assert_eq!(opened, vec![600.0, 900.0]);
    let closed = ev
        .iter()
        .filter(|e| matches!(e, EngineEvent::ChannelClosed { .. }))
        .count();
    assert_eq!(closed, 2);
}

/// Runs a signal 25 Hz above the fixed tuning through a gated worker; `commands` are sent after 3 s of audio.
/// Returns the tuning of the channel in the last status (what the AFC made of it).
fn last_tuning_with(commands: &[Command]) -> f64 {
    let mut sc = scenario();
    sc.primary.tx = TxParams::clean(625.0);
    let (audio, _) = render(&sc);
    let release = Arc::new(AtomicBool::new(false));
    let src = GatedSource {
        data: audio,
        pos: 0,
        hold_at: 8000 * 3,
        release: Arc::clone(&release),
    };
    let (w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    for c in commands {
        w.send(c.clone());
    }
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    ev.iter()
        .rev()
        .find_map(|e| match e {
            EngineEvent::Status { channels, .. } => channels.first().map(|c| c.freq_hz),
            _ => None,
        })
        .expect("a status with a channel")
}

#[test]
fn the_afc_choice_survives_a_rebuild_of_the_engine() {
    // with the AFC on (the default of the configuration) the channel moves towards the tone
    let on = last_tuning_with(&[Command::SetDecoder(DecoderKind::Classic)]);
    assert!(on > 610.0, "AFC on: the channel followed the tone, {on} Hz");
    // switched off before the rebuild, the engine built by the rebuild has it off: the tuning stays put
    let off = last_tuning_with(&[
        Command::SetAfc(false),
        Command::SetDecoder(DecoderKind::Classic),
    ]);
    assert!(
        (off - 600.0).abs() < 0.5,
        "AFC off survives the rebuild: {off} Hz"
    );
}

#[test]
fn set_afc_keeps_the_channels_and_the_choice_for_a_rebuild() {
    let (w, rx, release) = gated();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    w.send(Command::SetAfc(false));
    // a rebuild (decoder switch) keeps the choice and the stream going
    w.send(Command::SetDecoder(DecoderKind::Classic));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    assert!(
        !ev.iter().any(|e| matches!(e, EngineEvent::Error(_))),
        "{ev:?}"
    );
    let opened = ev
        .iter()
        .filter(|e| matches!(e, EngineEvent::ChannelOpened { .. }))
        .count();
    // SetAfc closed nothing (one opening for the start); the decoder switch reopened once
    assert_eq!(opened, 2);
}

#[test]
fn set_decoder_with_missing_model_reports_error_and_continues() {
    let (w, rx, release) = gated();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    w.send(Command::SetDecoder(DecoderKind::Neural {
        model_dir: "does/not/exist".into(),
    }));
    ev.extend(until(&rx, |e| matches!(e, EngineEvent::Error(_))));
    let before = ev.len();
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    // decoding went on after the error with the old decoder
    assert!(!chars(&ev[before..]).is_empty());
    let text = chars_to_string(&chars(&ev));
    assert!(text.contains("CQ TEST SP9ABC 5NN 14"), "{text}");
}

#[test]
fn set_decoder_switches_and_keeps_time_and_ids_monotonic() {
    let (w, rx, release) = gated();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    let t_switch = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Status { stream_time_s, .. } => Some(*stream_time_s),
            _ => None,
        })
        .next_back()
        .unwrap();
    w.send(Command::SetDecoder(DecoderKind::Classic));
    // old channel closes, new one opens at once, without waiting for audio
    let mark = ev.len();
    ev.extend(until(&rx, |e| {
        matches!(e, EngineEvent::ChannelOpened { .. })
    }));
    assert!(ev[mark..]
        .iter()
        .any(|e| matches!(e, EngineEvent::ChannelClosed { .. })));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    assert!(!ev.iter().any(|e| matches!(e, EngineEvent::Error(_))));
    let ids: Vec<u32> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids[1] > ids[0], "{ids:?}");
    // everything after the switch belongs to the new channel and continues the old clock
    let second = ev
        .iter()
        .position(|e| matches!(e, EngineEvent::ChannelOpened { channel, .. } if *channel == ids[1]))
        .unwrap();
    for e in &ev[second..] {
        match e {
            EngineEvent::Char { channel, ch } => {
                assert_eq!(*channel, ids[1]);
                assert!(ch.time_s >= t_switch - 0.1, "{} < {t_switch}", ch.time_s);
            }
            EngineEvent::ChannelClosed { channel, time_s } => {
                assert_eq!(*channel, ids[1]);
                assert!(*time_s >= t_switch);
            }
            _ => {}
        }
    }
    let times: Vec<f64> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Status { stream_time_s, .. } => Some(*stream_time_s),
            _ => None,
        })
        .collect();
    assert!(times.last().unwrap() > &t_switch);
    // the new engine decodes the rest of the scene
    assert!(!chars(&ev[second..]).is_empty());
    for w in times.windows(2) {
        assert!(w[1] >= w[0], "status time went backwards: {times:?}");
    }
}

#[test]
fn status_arrives_about_every_half_second_of_stream_time() {
    let data = vec![0.0f32; 8000 * 5];
    let src = VecSource {
        data,
        pos: 0,
        block: 4096,
        delay: Duration::ZERO,
    };
    let (_w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let ev = collect_until_closed(&rx);
    let times: Vec<f64> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Status { stream_time_s, .. } => Some(*stream_time_s),
            _ => None,
        })
        .collect();
    // 5 s of stream, blocks of 0.512 s: one status per block (spacing >= 0.5 s)
    assert!(times.len() >= 8 && times.len() <= 11, "{times:?}");
    for w in times.windows(2) {
        assert!(w[1] - w[0] >= 0.49, "{times:?}");
    }
}

/// Counts reads, to see whether the thread is still running.
struct CountingSource {
    reads: Arc<AtomicUsize>,
}

impl AudioSource for CountingSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        self.reads.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1));
        buf.len().min(800)
    }
    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

#[test]
fn dropped_receiver_ends_thread_without_stop() {
    let reads = Arc::new(AtomicUsize::new(0));
    let (w, rx) = Worker::spawn(
        cfg(),
        Box::new(CountingSource {
            reads: Arc::clone(&reads),
        }),
    )
    .unwrap();
    // wait for the first event, then drop the receiver
    let _ = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(rx);
    std::thread::sleep(Duration::from_millis(300));
    let a = reads.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(a, reads.load(Ordering::SeqCst), "thread still reading");
    w.stop();
}

#[test]
fn file_source_worker_decodes_clean_scenario_and_ends() {
    let (audio, _) = render(&scenario());
    let (_w, rx) = Worker::spawn(
        cfg(),
        Box::new(cw_engine::FileSource::new(audio, 8000, false)),
    )
    .unwrap();
    let ev = collect_until_closed(&rx);
    let text = chars_to_string(&chars(&ev));
    assert!(text.contains("CQ TEST SP9ABC 5NN 14"), "{text}");
}

#[test]
fn worker_reports_when_it_has_finished() {
    let src = cw_engine::FileSource::new(vec![0.0; 800], 8000, false);
    let (w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let _ = collect_until_closed(&rx);
    // the sender is dropped when the thread function returns; give the thread a moment to end
    let t = Instant::now();
    while !w.is_finished() && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(w.is_finished());
}

fn tmp_wav(name: &str) -> std::path::PathBuf {
    cw_testkit::temp_dir().join(format!("cw-worker-rec-{}-{name}", std::process::id()))
}

#[test]
fn recording_holds_the_raw_input_and_ends_with_the_source() {
    // nothing is delivered until the recording runs, so every sample must end up in the file
    let ((w, rx, release), audio) = gated_at(0);
    let path = tmp_wav("full.wav");
    w.send(Command::StartRecording(path.clone()));
    let mut ev = until(&rx, |e| matches!(e, EngineEvent::RecordingStarted { .. }));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    assert!(ev
        .iter()
        .any(|e| matches!(e, EngineEvent::RecordingStopped)));
    // status events report the growing recording
    assert!(ev.iter().any(|e| matches!(
        e,
        EngineEvent::Status { recording_s: Some(t), .. } if *t > 0.0
    )));
    let (x, rate) = cw_engine::wav::read_wav(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(rate, 8000);
    assert_eq!(x.len(), audio.len());
    for (a, b) in audio.iter().zip(&x) {
        let want = ((f64::from(a.clamp(-1.0, 1.0)) * 32767.0).round() / 32768.0) as f32;
        assert!((want - b).abs() < 1e-6, "{a}: {want} vs {b}");
    }
}

#[test]
fn recording_a_48k_input_is_written_at_8k() {
    // 4 s of a 620 Hz tone at 48 kHz; whatever part of it the recording catches ends up at 8 kHz
    let audio: Vec<f32> = (0..48_000 * 4)
        .map(|i| {
            (0.3 * (2.0 * std::f64::consts::PI * 620.0 * f64::from(i) / 48_000.0).sin()) as f32
        })
        .collect();
    let n = audio.len();
    let src = cw_engine::FileSource::new(audio, 48_000, false);
    let mut c = cfg();
    c.sample_rate = 48_000;
    let (w, rx) = Worker::spawn(c, Box::new(src)).unwrap();
    let path = tmp_wav("48k.wav");
    w.send(Command::StartRecording(path.clone()));
    let _ = collect_until_closed(&rx);
    let (x, rate) = cw_engine::wav::read_wav(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(rate, 8000);
    assert!(
        !x.is_empty() && x.len() * 6 <= n + 6,
        "{} samples for {n} input",
        x.len()
    );
}

/// Delivers samples up to a limit the test raises step by step; counts what was handed out.
struct LimitedSource {
    data: Vec<f32>,
    pos: usize,
    limit: Arc<AtomicUsize>,
    consumed: Arc<AtomicUsize>,
}

impl AudioSource for LimitedSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let limit = self.limit.load(Ordering::SeqCst).min(self.data.len());
        let n = 700.min(buf.len()).min(limit.saturating_sub(self.pos));
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        self.consumed.store(self.pos, Ordering::SeqCst);
        n
    }
    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

#[test]
fn start_data_stop_gives_a_file_of_exactly_the_processed_samples() {
    let (audio, _) = render(&scenario());
    let limit = Arc::new(AtomicUsize::new(0));
    let consumed = Arc::new(AtomicUsize::new(0));
    let src = LimitedSource {
        data: audio.clone(),
        pos: 0,
        limit: Arc::clone(&limit),
        consumed: Arc::clone(&consumed),
    };
    let (w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let path = tmp_wav("exact.wav");
    w.send(Command::StartRecording(path.clone()));
    let _ = until(&rx, |e| matches!(e, EngineEvent::RecordingStarted { .. }));
    limit.store(5000, Ordering::SeqCst);
    // `consumed` is updated by `read`; the command below is handled after that loop iteration
    let t = Instant::now();
    while consumed.load(Ordering::SeqCst) < 5000 && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(consumed.load(Ordering::SeqCst), 5000);
    w.send(Command::StopRecording);
    let _ = until(&rx, |e| matches!(e, EngineEvent::RecordingStopped));
    w.stop();
    let (x, rate) = cw_engine::wav::read_wav(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(rate, 8000);
    assert_eq!(x.len(), 5000);
    for (a, b) in audio.iter().zip(&x) {
        let want = ((f64::from(a.clamp(-1.0, 1.0)) * 32767.0).round() / 32768.0) as f32;
        assert!((want - b).abs() < 1e-6);
    }
}

#[test]
fn stop_recording_closes_a_valid_file() {
    let ((w, rx, release), _) = gated_at(0);
    let path = tmp_wav("stop.wav");
    w.send(Command::StartRecording(path.clone()));
    let _ = until(&rx, |e| matches!(e, EngineEvent::RecordingStarted { .. }));
    w.send(Command::StopRecording);
    let _ = until(&rx, |e| matches!(e, EngineEvent::RecordingStopped));
    release.store(true, Ordering::SeqCst);
    let ev = collect_until_closed(&rx);
    // after the stop nothing more is recorded and no second stop event comes
    assert!(!ev
        .iter()
        .any(|e| matches!(e, EngineEvent::RecordingStopped)));
    let (x, _) = cw_engine::wav::read_wav(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert!(x.is_empty());
}

#[test]
fn recording_start_failure_is_reported() {
    let ((w, rx, release), _) = gated_at(0);
    w.send(Command::StartRecording("/nonexistent-dir/x.wav".into()));
    let ev = until(&rx, |e| matches!(e, EngineEvent::RecordingStopped));
    assert!(ev.iter().any(|e| matches!(e, EngineEvent::Error(_))));
    assert!(!ev
        .iter()
        .any(|e| matches!(e, EngineEvent::RecordingStarted { .. })));
    release.store(true, Ordering::SeqCst);
    let _ = collect_until_closed(&rx);
}

#[test]
fn a_segmented_recording_writes_dated_files_and_ends_with_the_source() {
    let ((w, rx, release), audio) = gated_at(0);
    let dir = cw_testkit::temp_dir().join(format!("cw-worker-seg-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    w.send(Command::StartSegmentedRecording {
        dir: dir.clone(),
        prefix: "sess".into(),
        start_unix_s: 1_700_000_000.0,
        segment_s: 3600.0,
    });
    // the command is read before the first block is released
    std::thread::sleep(Duration::from_millis(100));
    release.store(true, Ordering::SeqCst);
    let ev = collect_until_closed(&rx);
    assert!(!ev.iter().any(|e| matches!(e, EngineEvent::Error(_))));
    let list = std::fs::read_to_string(dir.join("segments.jsonl")).unwrap();
    assert!(list.contains("sess-20231114-221320.wav"), "{list}");
    let (x, rate) = cw_engine::wav::read_wav(&dir.join("sess-20231114-221320.wav")).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(rate, 8000);
    assert_eq!(x.len(), audio.len());
}

#[test]
fn a_segmented_recording_that_cannot_start_reports_an_error_and_decoding_goes_on() {
    let ((w, rx, release), _) = gated_at(0);
    // a folder below a regular file cannot be created on any system (on Windows a made-up
    // absolute path such as "/proc/..." is a creatable folder on the current drive)
    let blocker =
        cw_testkit::temp_dir().join(format!("cw-worker-{}-no-such-dir", std::process::id()));
    std::fs::write(&blocker, b"").unwrap();
    w.send(Command::StartSegmentedRecording {
        dir: blocker.join("x"),
        prefix: "sess".into(),
        start_unix_s: 0.0,
        segment_s: 60.0,
    });
    let ev = until(&rx, |e| matches!(e, EngineEvent::Error(_)));
    assert!(ev.iter().any(|e| matches!(e, EngineEvent::Error(_))));
    release.store(true, Ordering::SeqCst);
    let ev = collect_until_closed(&rx);
    assert!(ev.iter().any(|e| matches!(e, EngineEvent::Status { .. })));
    std::fs::remove_file(&blocker).ok();
}

#[test]
fn shift_tracks_moves_the_channel_and_the_mode_and_closes_nothing() {
    let (w, rx, release) = gated();
    let mut ev = until(
        &rx,
        |e| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4),
    );
    w.send(Command::SetAfc(false));
    w.send(Command::ShiftTracks(120.0));
    // a rebuild keeps the shifted frequency of the mode: the new channel opens there, not at the old one
    w.send(Command::SetDecoder(DecoderKind::Classic));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    let opened: Vec<f64> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened { freq_hz, .. } => Some(*freq_hz),
            _ => None,
        })
        .collect();
    assert_eq!(opened.len(), 2, "{opened:?}");
    assert!((opened[0] - 600.0).abs() < 1e-9, "{opened:?}");
    assert!((opened[1] - 720.0).abs() < 1e-9, "{opened:?}");
}

#[test]
fn a_turn_of_the_dial_and_another_band_reach_the_engine() {
    // T39.36: the tone that is listened to stays, so the channel that a rebuild opens is there again
    let (w, rx, release) = gated();
    let status = |e: &EngineEvent| matches!(e, EngineEvent::Status { stream_time_s, .. } if *stream_time_s > 2.4);
    let mut ev = until(&rx, status);
    let one = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    w.send(Command::SetMode(one.clone()));
    w.send(Command::TurnDial(-60.0));
    w.send(Command::LeaveBand(one));
    w.send(Command::SetDecoder(DecoderKind::Classic));
    release.store(true, Ordering::SeqCst);
    ev.extend(collect_until_closed(&rx));
    let told: Vec<String> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened { freq_hz, .. } => Some(format!("+{freq_hz:.0}")),
            EngineEvent::ChannelClosed { .. } => Some("-".into()),
            EngineEvent::DialTurned {
                delta_hz, tone_hz, ..
            } => Some(format!("{delta_hz:.0} {tone_hz:?}")),
            _ => None,
        })
        .collect();
    let turned = "-60 Some(600.0)";
    let want = ["+600", "-", "+600", turned, "-", "+600", "-", "+600", "-"];
    assert_eq!(told, want);
}

#[test]
fn a_file_that_is_played_through_is_decoded_as_before_with_or_without_the_control() {
    // T55.6: the control (pause and seek) changes nothing for a play-through that does not use it
    let (audio, _) = render(&scenario());
    let plain = {
        let (_w, rx) = Worker::spawn(
            cfg(),
            Box::new(cw_engine::FileSource::new(audio.clone(), 8000, false)),
        )
        .unwrap();
        chars_to_string(&chars(&collect_until_closed(&rx)))
    };
    let (src, _ctl) = cw_engine::FileSource::with_control(audio, 8000, false, 0);
    let (_w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let controlled = chars_to_string(&chars(&collect_until_closed(&rx)));
    assert_eq!(plain, controlled);
    assert!(plain.contains("CQ TEST SP9ABC 5NN 14"), "{plain}");
}

#[test]
fn a_seek_starts_a_new_decoder_at_the_new_place_and_the_stream_time_goes_on() {
    let (audio, _) = render(&scenario());
    let (src, ctl) = cw_engine::FileSource::with_control(audio.clone(), 8000, false, 0);
    // asked before the first read: the file goes to its middle at once; what is decoded comes from there
    let middle = audio.len() / 2;
    ctl.seek_to(middle as u64);
    let (_w, rx) = Worker::spawn(cfg(), Box::new(src)).unwrap();
    let ev = collect_until_closed(&rx);
    let text = chars_to_string(&chars(&ev));
    assert!(text.contains("5NN 14"), "{text}");
    assert!(
        !text.contains("VVV VVV CQ"),
        "the first half was skipped: {text}"
    );
    // the decoder before the jump was closed and a new one opened: a channel closed before the audio, one opened after it
    let opened = ev
        .iter()
        .filter(|e| matches!(e, EngineEvent::ChannelOpened { .. }))
        .count();
    assert!(opened >= 2, "{opened}");
    // the stream time of the events does not go back
    let mut last = 0.0f64;
    for e in &ev {
        if let EngineEvent::Status { stream_time_s, .. } = e {
            assert!(*stream_time_s + 1e-9 >= last);
            last = *stream_time_s;
        }
    }
}
