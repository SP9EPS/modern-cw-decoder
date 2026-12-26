#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// socket pairs (`std::os::unix`): the test runs on Unix only
#![cfg(unix)]
//! What becomes of a change of the settings of a helper's device: done, coerced or refused, and always said to the caller, while the
//! frames go on.

use cw_engine::AudioSource;
use cw_sdr::proto::{
    encode_data, encode_text, DeviceEntry, FrameKind, Reply, Request, SampleFormat,
};
use cw_sdr::rx::{center_for, SdrAudioSource};
use cw_sdr::{
    serve, Command, CommandAnswer, DeviceError, DeviceFactory, DeviceInfo, Host, IqDevice,
    LateAnswer, LinkState, MarkKind, Piece, Receiver, ReceiverConfig, Remote, Settings,
};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const CENTER: f64 = 7_015_000.0;
const RATE: u32 = 96_000;

fn settings() -> Settings {
    Settings {
        center_hz: CENTER,
        sample_rate: RATE,
        gain_db: None,
        agc: false,
        antenna: None,
    }
}

fn cfg() -> ReceiverConfig {
    ReceiverConfig {
        ring_frames: 1 << 14,
        block_frames: 1000,
        mark_capacity: 256,
        reconnect_min: Duration::from_millis(5),
        reconnect_max: Duration::from_millis(20),
        lossless: true,
    }
}

/// A device whose frames say on which centre they were received; it takes 7.0 to 7.2 MHz and a gain of at most 20 dB.
struct Honest(Settings);

impl IqDevice for Honest {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: "honest".into(),
            sample_rates: Vec::new(),
            center_range_hz: (7.0e6, 7.2e6),
        }
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        self.0 = s.clone();
        Ok(s.clone())
    }
    fn read(&mut self, out: &mut [(f32, f32)]) -> Result<usize, DeviceError> {
        out.fill(((self.0.center_hz / 1e7) as f32, 0.0));
        Ok(out.len())
    }
    fn apply(&mut self, c: &Command) -> Result<Settings, DeviceError> {
        match c {
            Command::Retune(hz) if (7.0e6..=7.2e6).contains(hz) => self.0.center_hz = *hz,
            Command::Gain(g) => self.0.gain_db = Some(g.min(20.0)),
            Command::Retune(_) => return Err(DeviceError::Refused("out of range".into())),
            _ => return Err(DeviceError::Unsupported("no such switch".into())),
        }
        Ok(self.0.clone())
    }
    fn stop(&mut self) {}
}

struct HonestHost {
    fixed: bool,
}

impl Host for HonestHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        Vec::new()
    }
    fn open(&mut self, _: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        Ok(Box::new(Honest(settings())))
    }
    fn fixed_settings(&self) -> Option<String> {
        self.fixed.then(|| "set in another place".to_string())
    }
}

fn once(remote: Remote) -> DeviceFactory {
    let mut slot = Some(remote.into_device("x", SampleFormat::Cf32));
    Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    })
}

fn receiver(fixed: bool) -> Receiver {
    let (a, b) = UnixStream::pair().unwrap();
    let b_read = b.try_clone().unwrap();
    std::thread::spawn(move || {
        let _ = serve(BufReader::new(b_read), b, HonestHost { fixed }, "h", cfg());
    });
    let remote = Remote::connect(a.try_clone().unwrap(), a).unwrap();
    Receiver::spawn(once(remote), settings(), cfg()).unwrap()
}

/// Reads on until `n` answers came; every frame must be on the centre the marks have announced. Returns the answers and the frames read.
fn answers(rx: &mut Receiver, center: &mut f64, n: usize) -> (Vec<CommandAnswer>, u64) {
    let (mut got, mut frames) = (Vec::new(), 0u64);
    let t0 = Instant::now();
    while got.len() < n {
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "{got:?} {}",
            rx.last_error()
        );
        rx.drain(1 << 14, |p| match p {
            Piece::Frames(f) => {
                let want = (*center / 1e7) as f32;
                assert!(f.iter().all(|x| x.0 == want), "a frame off its centre");
                frames += f.len() as u64;
            }
            Piece::Mark(m) => {
                if let MarkKind::Retune { center_hz } = m.kind {
                    *center = center_hz;
                }
            }
        });
        got.extend(std::iter::from_fn(|| rx.take_answer()));
        std::thread::sleep(Duration::from_millis(1));
    }
    (got, frames)
}

#[test]
fn a_refused_change_reaches_the_caller_and_the_settings_stay() {
    let mut rx = receiver(false);
    let mut center = CENTER;
    let bad = rx.command(Command::Retune(14.0e6)).unwrap();
    let agc = rx.command(Command::Agc(true)).unwrap();
    let (got, _) = answers(&mut rx, &mut center, 2);
    assert_eq!((got[0].id, got[1].id), (bad, agc));
    // the reason once, without the words the two programs put before it
    assert_eq!(got[0].result, Err("out of range".to_string()));
    assert_eq!(got[1].result, Err("no such switch".to_string()));
    assert_eq!(rx.settings(), settings());
    assert_eq!(rx.counters().snapshot().command_errors, 2);
    assert_eq!(rx.link_state(), LinkState::Running);

    // and an accepted one still works: the new centre holds exactly from its mark on (`answers` looks at every frame)
    rx.command(Command::Retune(7_100_000.0)).unwrap();
    // the device takes less gain than asked for: the settings say what is in force
    rx.command(Command::Gain(35.0)).unwrap();
    let (got, _) = answers(&mut rx, &mut center, 2);
    assert!(got.iter().all(|a| a.result.is_ok()), "{got:?}");
    // the mark came before the answer
    assert_eq!(center, 7_100_000.0);
    assert_eq!(rx.settings().center_hz, 7_100_000.0);
    assert_eq!(rx.settings().gain_db, Some(20.0));
}

#[test]
fn a_helper_with_fixed_settings_refuses_every_change() {
    let mut rx = receiver(true);
    for c in [
        Command::Retune(7_050_000.0),
        Command::Rate(48_000),
        Command::Gain(10.0),
        Command::Agc(true),
        Command::Antenna("A".into()),
    ] {
        rx.command(c).unwrap();
    }
    let (got, _) = answers(&mut rx, &mut { CENTER }, 5);
    assert!(got
        .iter()
        .all(|a| a.result == Err("set in another place".to_string())));
    assert_eq!(rx.settings(), settings());
}

/// Reads the source until the change `id` is answered.
fn settle(src: &mut SdrAudioSource, id: u64) -> CommandAnswer {
    let h = src.handle();
    let mut buf = vec![0.0f32; 512];
    let t0 = Instant::now();
    loop {
        src.read(&mut buf);
        if let Some(a) = h.answers_after(id - 1).into_iter().next() {
            return a;
        }
        assert!(t0.elapsed() < Duration::from_secs(20));
    }
}

#[test]
fn after_a_refused_jump_the_dial_is_again_the_one_received() {
    let dial = 7_030_000.0;
    let mut src = SdrAudioSource::new(receiver(false), dial, false).unwrap();
    let h = src.handle();
    let id = h.move_dial(14_030_000.0, RATE).expect("needs a retune");
    let a = settle(&mut src, id);
    assert_eq!(a.command, Command::Retune(center_for(14_030_000.0)));
    assert_eq!(a.result, Err("out of range".to_string()));
    assert_eq!(h.dial_hz(), dial);
    assert_eq!(h.settings().center_hz, CENTER);
    // the next step is counted from the centre that is there, not from the refused one
    assert_eq!(h.move_dial(dial + 1000.0, RATE), None);
    // a jump the receiver takes
    let id = h.move_dial(7_100_000.0, RATE).expect("needs a retune");
    assert_eq!(settle(&mut src, id).result, Ok(()));
    let mut buf = vec![0.0f32; 512];
    let t0 = Instant::now();
    while h.axis_log().last().unwrap().center_hz != center_for(7_100_000.0) {
        src.read(&mut buf);
        assert!(t0.elapsed() < Duration::from_secs(20));
    }
    assert_eq!(h.axis_log().last().unwrap().dial_hz, 7_100_000.0);
    assert_eq!(h.dial_hz(), 7_100_000.0);
}

#[test]
fn a_refusal_does_not_take_back_a_later_jump() {
    let mut src = SdrAudioSource::new(receiver(false), 7_030_000.0, false).unwrap();
    let h = src.handle();
    h.move_dial(14_030_000.0, RATE).unwrap();
    let id = h.move_dial(7_100_000.0, RATE).expect("needs a retune");
    assert_eq!(settle(&mut src, id).result, Ok(()));
    let all = h.answers_after(0);
    assert_eq!(all.len(), 2);
    assert!(all[0].result.is_err());
    assert_eq!(h.dial_hz(), 7_100_000.0);
}

/// Two jumps in a row, the first taken and the second refused: the dial is that of the first, everywhere.
#[test]
fn a_refusal_after_an_accepted_jump_goes_back_to_that_jump() {
    for _ in 0..20 {
        let mut src = SdrAudioSource::new(receiver(false), 7_030_000.0, false).unwrap();
        let h = src.handle();
        h.move_dial(7_100_000.0, RATE).unwrap();
        let id = h.move_dial(14_030_000.0, RATE).unwrap();
        assert!(settle(&mut src, id).result.is_err());
        let axis = *h.axis_log().last().unwrap();
        assert_eq!(axis.center_hz, center_for(7_100_000.0));
        assert_eq!((axis.dial_hz, h.dial_hz()), (7_100_000.0, 7_100_000.0));
    }
}

/// The dial comes near the spike of the SDR, so a retune is asked for and refused; the dial still fits the stream and stays.
#[test]
fn a_dial_that_fits_the_old_centre_stays_after_a_refusal() {
    let (a, b) = UnixStream::pair().unwrap();
    let b_read = b.try_clone().unwrap();
    std::thread::spawn(move || {
        let _ = serve(
            BufReader::new(b_read),
            b,
            HonestHost { fixed: true },
            "h",
            cfg(),
        );
    });
    let remote = Remote::connect(a.try_clone().unwrap(), a).unwrap();
    let rx = Receiver::spawn(once(remote), settings(), cfg()).unwrap();
    let mut src = SdrAudioSource::new(rx, 7_030_000.0, false).unwrap();
    let h = src.handle();
    let near = CENTER - 1000.0;
    let id = h.move_dial(near, RATE).expect("too near the spike");
    assert!(settle(&mut src, id).result.is_err());
    assert_eq!(h.dial_hz(), near);
    assert_eq!(h.axis_log().last().unwrap().dial_hz, near);
}

/// Answers late: refuses a retune (as a helper that gave the device up does) and then carries it out after all.
struct Belated(Honest, Vec<LateAnswer>);

impl IqDevice for Belated {
    fn describe(&self) -> DeviceInfo {
        self.0.describe()
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        self.0.start(s)
    }
    fn read(&mut self, out: &mut [(f32, f32)]) -> Result<usize, DeviceError> {
        self.0.read(out)
    }
    fn apply(&mut self, c: &Command) -> Result<Settings, DeviceError> {
        let before = self.0 .0.clone();
        let after = self.0.apply(c)?;
        self.1.push(LateAnswer::Settings(after));
        self.1
            .push(LateAnswer::Refused(DeviceError::Refused("too late".into())));
        Ok(before)
    }
    fn answers_late(&self) -> bool {
        true
    }
    fn late_answer(&mut self) -> Option<LateAnswer> {
        self.1.pop()
    }
    fn stop(&mut self) {}
}

#[test]
fn a_jump_carried_out_after_its_refusal_takes_the_dial_with_it() {
    let mut slot = Some(Box::new(Belated(Honest(settings()), Vec::new())) as Box<dyn IqDevice>);
    let factory: DeviceFactory = Box::new(move || slot.take().ok_or(DeviceError::Disconnected));
    let rx = Receiver::spawn(factory, settings(), cfg()).unwrap();
    let mut src = SdrAudioSource::new(rx, 7_030_000.0, false).unwrap();
    let h = src.handle();
    let id = h.move_dial(7_100_000.0, RATE).unwrap();
    assert!(settle(&mut src, id).result.is_err());
    let mut buf = vec![0.0f32; 512];
    let t0 = Instant::now();
    while h.axis_log().last().unwrap().center_hz != center_for(7_100_000.0)
        || h.dial_hz() != 7_100_000.0
    {
        src.read(&mut buf);
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "{:?} {}",
            h.axis_log(),
            h.dial_hz()
        );
    }
}

/// A helper that streams and never answers a `set`: the frames go on, nothing counts as changed, and when the helper goes away the change
/// is reported as not made.
#[test]
fn the_frames_go_on_while_an_answer_is_missing() {
    let (a, b) = UnixStream::pair().unwrap();
    let mut lines = BufReader::new(b.try_clone().unwrap());
    let mut out = b;
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        encode_text(
            &mut buf,
            FrameKind::Hello,
            r#"{"proto":"CWIQ/1","helper":"mute"}"#,
        );
        out.write_all(&buf).unwrap();
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        assert!(matches!(
            Request::parse(line.trim()),
            Ok(Request::Open { .. })
        ));
        buf.clear();
        let opened = Reply::Opened {
            name: "mute".into(),
            settings: settings(),
        };
        encode_text(&mut buf, FrameKind::Reply, &opened.to_text());
        // 200 blocks, about a second
        for n in 0..200u64 {
            encode_data(
                &mut buf,
                n * 480,
                SampleFormat::Cf32,
                &[((CENTER / 1e7) as f32, 0.0); 480],
            );
            out.write_all(&buf).unwrap();
            buf.clear();
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let remote = Remote::connect(a.try_clone().unwrap(), a).unwrap();
    let mut rx = Receiver::spawn(once(remote), settings(), cfg()).unwrap();
    rx.command(Command::Retune(7_100_000.0)).unwrap();
    let (got, frames) = answers(&mut rx, &mut { CENTER }, 1);
    assert_eq!(
        got[0].result,
        Err("the receiver was lost before it answered".to_string())
    );
    assert_eq!(rx.settings().center_hz, CENTER);
    assert!(frames > 90_000, "{frames} frames of 96000");
}

/// A program of the version before this change reads the new answer to `set` as "ok".
#[test]
fn the_new_answer_is_read_by_an_older_program_and_the_old_one_by_this() {
    #[derive(serde::Deserialize, Debug, PartialEq)]
    #[serde(tag = "re", rename_all = "lowercase", deny_unknown_fields)]
    enum Older {
        Ok,
    }
    let new = Reply::Ok {
        settings: Some(settings()),
    }
    .to_text();
    assert_eq!(serde_json::from_str::<Older>(&new).unwrap(), Older::Ok);
    assert_eq!(
        Reply::parse(r#"{"re":"ok"}"#).unwrap(),
        Reply::Ok { settings: None }
    );
    assert_eq!(Reply::Ok { settings: None }.to_text(), r#"{"re":"ok"}"#);
}
