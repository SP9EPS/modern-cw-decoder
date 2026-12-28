//! Listening to one track of the open IQ file (T43.8, M43): [`Listen`] runs a thread that reads the file with a
//! [`cw_iq::listen::Listener`] from the time the window is at and plays the audio on the output device ([`cw_audio::Playback`]). The
//! window sends commands (tune to a track from a time, pause, settings, stop) and polls [`Listen::state`]; the thread keeps the ring
//! of the device about [`TARGET_QUEUE_S`] full. One track at a time; a new tune replaces the old.

use crate::strings::{fill, s as txt};
use cw_audio::{AudioError, Playback};
use cw_iq::iqfile::IqReader;
use cw_iq::listen::{Listener, DEFAULT_PITCH_HZ, DEFAULT_WIDTH_HZ};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Seconds of audio the thread keeps queued on the device.
pub const TARGET_QUEUE_S: f64 = 0.4;
/// 8 kHz samples read at a time (0.1 s).
const BLOCK: usize = 800;
/// The rate of the audio the listener makes, Hz.
const INPUT_RATE: u32 = cw_audio::INPUT_RATE;

/// The highest tone the person can choose, Hz.
pub const PITCH_MAX_HZ: f64 = 1500.0;
/// The narrowest and the widest filter the person can choose, Hz.
pub const WIDTH_MIN_HZ: f64 = 200.0;
/// See [`WIDTH_MIN_HZ`].
pub const WIDTH_MAX_HZ: f64 = 1000.0;

/// The settings of the sound the person can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenSettings {
    /// The pitch of the tone, Hz.
    pub pitch_hz: f64,
    /// The width of the channel filter, Hz.
    pub width_hz: f64,
    /// The volume, 0 to 1.
    pub volume: f32,
}

impl ListenSettings {
    /// The lowest tone a filter of `width_hz` allows (the band of the filter must not reach below the tone's image), at least 300 Hz.
    pub fn lowest_pitch_hz(width_hz: f64) -> f64 {
        (width_hz / 2.0 + 150.0).max(300.0)
    }
}

impl Default for ListenSettings {
    fn default() -> Self {
        ListenSettings {
            pitch_hz: DEFAULT_PITCH_HZ,
            width_hz: DEFAULT_WIDTH_HZ,
            volume: 0.5,
        }
    }
}

enum Cmd {
    /// Listen to the signal at `bb_hz` from `from_s` with these settings; `playing` = sound now.
    Tune {
        bb_hz: f64,
        from_s: f64,
        playing: bool,
        settings: ListenSettings,
    },
    Settings(ListenSettings),
    /// Another output device (`None` = the system default).
    Device(Option<String>),
    Stop,
}

/// Why there is no sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenError {
    /// The system has no output device (the default one was asked for).
    NoOutput,
    /// The chosen output device is not there (it was unplugged, or the name is of another computer).
    DeviceMissing(String),
    /// The file cannot be read for the sound (the system's text).
    File(String),
    /// Anything else the audio backend says (its own text).
    Other(String),
}

impl ListenError {
    /// The error in the language of the window.
    pub(crate) fn text(&self) -> String {
        match self {
            ListenError::NoOutput => txt().iq_listen_err_no_output.to_string(),
            ListenError::DeviceMissing(n) => fill(txt().iq_listen_err_device, &[n]),
            ListenError::File(t) => fill(txt().iq_listen_err_file, &[t]),
            ListenError::Other(t) => fill(txt().iq_listen_no_device, &[t]),
        }
    }
}

/// What the window sees of the thread.
#[derive(Clone, Debug, Default)]
pub struct ListenState {
    /// The track is tuned (a listener exists).
    pub tuned: bool,
    /// The time of the file of the sound that is being played now, seconds.
    pub position_s: f64,
    /// Callbacks of the device that found no audio while it was meant to play (the count the 10-minute check of L5 reads: it must
    /// stay 0 while the playback runs at 1x and the sound is not paused).
    pub underruns: u64,
    /// Why there is no sound (no output device, a device that went away, a file that cannot be read).
    pub error: Option<ListenError>,
    /// The name of the output device the sound plays on (empty before the first start).
    pub device: String,
}

#[derive(Default)]
struct Shared {
    state: Mutex<ListenState>,
    quit: AtomicBool,
}

/// What a failed start of the output stream says to the person.
pub(crate) fn output_error(e: &AudioError) -> ListenError {
    match e {
        AudioError::OutputDeviceNotFound(n) if n == "default output" => ListenError::NoOutput,
        AudioError::OutputDeviceNotFound(n) => ListenError::DeviceMissing(n.clone()),
        other => ListenError::Other(other.to_string()),
    }
}

/// The thread of the listening of one open file.
pub struct Listen {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Listen {
    /// Starts the thread for the file at `path` (it opens the file and the output device when it is first tuned); `device` is the
    /// output device (`None` = the system default).
    pub fn new(path: PathBuf, device: Option<String>) -> Self {
        let (tx, rx) = channel::<Cmd>();
        let shared = Arc::new(Shared::default());
        let sh = Arc::clone(&shared);
        let handle = std::thread::spawn(move || {
            let mut device = device;
            let mut reader: Option<IqReader> = None;
            let mut playback: Option<Playback> = None;
            let mut listener: Option<Listener> = None;
            let mut settings = ListenSettings::default();
            let mut playing = false;
            let mut carry: Vec<f32> = Vec::new();
            let mut bb: f64 = 0.0;
            // audio has been queued since the last flush (a callback that finds the ring empty is then an underrun)
            let mut fed = false;
            let set_error = |e: Option<ListenError>| {
                if let Ok(mut s) = sh.state.lock() {
                    s.error = e;
                }
            };
            // opens the output device (again); a success clears an error of the device
            let open_playback =
                |playback: &mut Option<Playback>, device: &Option<String>, volume: f32| {
                    match Playback::new(device.as_deref()) {
                        Ok(mut pb) => {
                            pb.set_volume(volume);
                            if let Ok(mut s) = sh.state.lock() {
                                s.device = pb.device_name().to_string();
                                if !matches!(s.error, Some(ListenError::File(_))) {
                                    s.error = None;
                                }
                            }
                            *playback = Some(pb);
                        }
                        Err(e) => {
                            *playback = None;
                            set_error(Some(output_error(&e)));
                        }
                    }
                };
            // a new converter at `at` seconds (a new track, a jump, a new pitch or width)
            let make_listener = |reader: &Option<IqReader>,
                                 bb: f64,
                                 at: f64,
                                 s: &ListenSettings|
             -> Option<Listener> {
                let r = reader.as_ref()?;
                let m = r.meta();
                Listener::new(
                    m.sample_rate,
                    m.frames,
                    bb,
                    at,
                    s.pitch_hz,
                    s.width_hz,
                    None,
                )
                .map_err(|e| set_error(Some(ListenError::File(e.to_string()))))
                .ok()
            };
            // where the sound is now: the position of the listener minus what was read ahead of the device
            let heard = |l: &Listener, pb: Option<&Playback>, carry: &[f32]| {
                (l.position_s()
                    - carry.len() as f64 / f64::from(INPUT_RATE)
                    - pb.map_or(0.0, Playback::queued_s))
                .max(0.0)
            };
            while !sh.quit.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(15)) {
                    Ok(Cmd::Tune {
                        bb_hz,
                        from_s,
                        playing: p,
                        settings: s,
                    }) => {
                        bb = bb_hz;
                        settings = s;
                        playing = p;
                        carry.clear();
                        fed = false;
                        if reader.is_none() {
                            match IqReader::open(&path) {
                                Ok(r) => reader = Some(r),
                                Err(e) => set_error(Some(ListenError::File(e.to_string()))),
                            }
                        }
                        // a stream that reported an error is dead: it is opened anew
                        if playback.as_ref().is_some_and(|pb| pb.error().is_some()) {
                            playback = None;
                        }
                        match playback.as_mut() {
                            Some(pb) => {
                                pb.set_volume(settings.volume);
                                pb.flush();
                            }
                            None => open_playback(&mut playback, &device, settings.volume),
                        }
                        listener = make_listener(&reader, bb, from_s, &settings);
                        if let Ok(mut st) = sh.state.lock() {
                            st.tuned = listener.is_some();
                            st.position_s = from_s;
                        }
                    }
                    Ok(Cmd::Settings(s)) => {
                        let retune = (s.pitch_hz - settings.pitch_hz).abs() > 1e-9
                            || (s.width_hz - settings.width_hz).abs() > 1e-9;
                        settings = s;
                        if let Some(pb) = playback.as_mut() {
                            pb.set_volume(s.volume);
                        }
                        // a new pitch or width is a new converter, from where the sound is (not from where it was read to)
                        if retune {
                            if let Some(l) = listener.as_ref() {
                                let at = heard(l, playback.as_ref(), &carry);
                                carry.clear();
                                fed = false;
                                if let Some(pb) = playback.as_mut() {
                                    pb.flush();
                                }
                                listener = make_listener(&reader, bb, at, &settings);
                            }
                        }
                    }
                    Ok(Cmd::Device(d)) => {
                        if d != device {
                            device = d;
                            let at = listener
                                .as_ref()
                                .map(|l| heard(l, playback.as_ref(), &carry));
                            playback = None;
                            carry.clear();
                            fed = false;
                            if let Some(at) = at {
                                // the audio read ahead went with the old device: from where it was heard
                                open_playback(&mut playback, &device, settings.volume);
                                listener = make_listener(&reader, bb, at, &settings);
                            } else if let Ok(mut st) = sh.state.lock() {
                                // nothing to play: a new start opens the device (an error of the old device is not of the new one)
                                st.device.clear();
                                if !matches!(st.error, Some(ListenError::File(_))) {
                                    st.error = None;
                                }
                            }
                        }
                    }
                    Ok(Cmd::Stop) => {
                        listener = None;
                        carry.clear();
                        fed = false;
                        if let Some(pb) = playback.as_mut() {
                            pb.flush();
                            pb.arm(false);
                        }
                        if let Ok(mut st) = sh.state.lock() {
                            st.tuned = false;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                // a device that went away: the stream is dead, the person is told and the next start tries again
                if let Some(pb) = playback.as_ref() {
                    if pb.error().is_some() {
                        let name = pb.device_name().to_string();
                        playback = None;
                        fed = false;
                        set_error(Some(ListenError::DeviceMissing(name)));
                    }
                }
                // keep the device fed
                let mut feeding = false;
                if let (true, Some(pb), Some(l), Some(r)) = (
                    playing,
                    playback.as_mut(),
                    listener.as_mut(),
                    reader.as_mut(),
                ) {
                    if !carry.is_empty() {
                        let n = pb.push(&carry);
                        fed |= n > 0;
                        carry.drain(..n);
                    }
                    while carry.is_empty() && pb.queued_s() < TARGET_QUEUE_S && !l.finished() {
                        match l.read(r, BLOCK) {
                            Ok(a) => {
                                let n = pb.push(&a);
                                fed |= n > 0;
                                if n < a.len() {
                                    carry.extend_from_slice(&a[n..]);
                                    break;
                                }
                            }
                            Err(e) => {
                                set_error(Some(ListenError::File(e.to_string())));
                                listener = None;
                                break;
                            }
                        }
                    }
                    if let Some(l) = listener.as_ref() {
                        // an empty ring counts only while the sound runs: not when it is paused, before the first block of a start
                        // and not once the whole file was read (the end of the audio is not a gap)
                        feeding = fed && !l.finished();
                        if let Ok(mut st) = sh.state.lock() {
                            st.position_s = heard(l, Some(pb), &carry);
                        }
                    }
                }
                if let Some(pb) = playback.as_mut() {
                    pb.arm(feeding);
                    if let Ok(mut st) = sh.state.lock() {
                        st.underruns = pb.underruns();
                    }
                }
            }
        });
        Listen {
            tx,
            shared,
            handle: Some(handle),
        }
    }

    /// Listens to the signal at `bb_hz` from `from_s` seconds of the file with these settings; `playing` = with sound now.
    pub fn tune(&self, bb_hz: f64, from_s: f64, playing: bool, settings: ListenSettings) {
        let _ = self.tx.send(Cmd::Tune {
            bb_hz,
            from_s,
            playing,
            settings,
        });
    }

    /// New settings of the sound.
    pub fn settings(&self, s: ListenSettings) {
        let _ = self.tx.send(Cmd::Settings(s));
    }

    /// Plays on another output device from now on (`None` = the system default).
    pub fn set_device(&self, device: Option<String>) {
        let _ = self.tx.send(Cmd::Device(device));
    }

    /// Stops listening.
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    /// What the thread says now.
    pub fn state(&self) -> ListenState {
        self.shared
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
}

impl Drop for Listen {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_start_at_the_agreed_tone_and_filter() {
        let s = ListenSettings::default();
        assert!((s.pitch_hz - 600.0).abs() < 1e-9);
        assert!((s.width_hz - 400.0).abs() < 1e-9);
        assert!(s.volume > 0.0 && s.volume <= 1.0);
    }

    #[test]
    fn what_the_output_stream_could_not_open_is_told_as_a_missing_default_a_missing_device_or_the_backends_words(
    ) {
        let e = |e: AudioError| output_error(&e);
        assert_eq!(
            e(AudioError::OutputDeviceNotFound("default output".into())),
            ListenError::NoOutput
        );
        assert_eq!(
            e(AudioError::OutputDeviceNotFound("USB Audio".into())),
            ListenError::DeviceMissing("USB Audio".into())
        );
        assert!(matches!(
            e(AudioError::Backend("busy".into())),
            ListenError::Other(t) if t.contains("busy")
        ));
    }

    /// T67.46c, B12: the reason is a sentence of the language of the window, with the name of the device in it.
    #[test]
    fn a_missing_output_device_is_told_in_the_language_of_the_window() {
        use crate::strings::{with_lang, Lang};
        let missing = output_error(&AudioError::OutputDeviceNotFound("USB Audio".into()));
        let none = output_error(&AudioError::OutputDeviceNotFound("default output".into()));
        let english = with_lang(Lang::En, || (missing.text(), none.text()));
        for lang in Lang::ALL {
            let (m, n) = with_lang(lang, || (missing.text(), none.text()));
            assert!(m.contains("USB Audio"), "{lang:?}: {m}");
            assert!(
                !m.contains("not found") || lang == Lang::En,
                "{lang:?}: {m}"
            );
            assert!(
                lang == Lang::En || (m != english.0 && n != english.1),
                "{lang:?}: {m} | {n}"
            );
        }
    }

    #[test]
    fn a_wider_filter_needs_a_higher_tone_and_the_range_is_the_one_of_the_page() {
        assert!((ListenSettings::lowest_pitch_hz(400.0) - 350.0).abs() < 1e-9);
        assert!((ListenSettings::lowest_pitch_hz(1000.0) - 650.0).abs() < 1e-9);
        assert!((ListenSettings::lowest_pitch_hz(200.0) - 300.0).abs() < 1e-9);
        assert!(ListenSettings::lowest_pitch_hz(WIDTH_MAX_HZ) < PITCH_MAX_HZ);
    }

    #[test]
    fn a_missing_file_or_device_is_a_message_not_a_panic() {
        let l = Listen::new(PathBuf::from("/no/such/file.wav"), None);
        l.tune(1000.0, 0.0, true, ListenSettings::default());
        std::thread::sleep(Duration::from_millis(200));
        let st = l.state();
        assert!(!st.tuned);
        assert!(st.error.is_some());
        // another output device with nothing to play: the thread takes the command, forgets the old device and does not panic
        l.set_device(Some("no such device".into()));
        // (the thread may be busy opening the audio device of the first tune: it takes the command when it is done)
        let t0 = std::time::Instant::now();
        while !l.state().device.is_empty() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(l.state().device.is_empty() && !l.state().tuned);
        l.stop();
        drop(l);
    }
}
