//! Demo mode (T15.2): the window with simulated audio and no radio, plus screenshots.
//!
//! `cw-app --demo <name>` plays a scene rendered by `cw-sim` (fixed seeds, so every run is the
//! same). With `--demo-seconds N --shot file.ppm` the audio is played faster than real time,
//! the window is captured once the stream reaches N seconds, written as a PPM file and closed.

use cw_engine::AudioSource;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Sample rate of the simulator output.
pub const DEMO_RATE: u32 = 8000;

/// Root seed of the demo scenes (own value; not used by any benchmark suite).
pub const DEMO_SEED: u64 = 20_261_130;

/// The operator's callsign in the demo when the settings have none (never written to the
/// user's settings file: the demo uses a temporary one).
pub const DEMO_MY_CALL: &str = "SP9XYZ";

/// Tone of every demo station, Hz (the default tuning of the window).
pub const DEMO_FREQ_HZ: f64 = 600.0;

/// How much faster than real time the audio plays when a screenshot is requested.
pub const SHOT_SPEED: f64 = 10.0;

/// Names accepted by `--demo`.
pub const DEMO_NAMES: [&str; 5] = ["ragchew", "contest", "dx", "weak", "rtty"];

/// A demo scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoName {
    /// Two stations in a casual conversation, 20 WPM.
    Ragchew,
    /// A CQ station working three callers, 30 WPM.
    Contest,
    /// A DX station that answers pile-up callers, with one answer to `SP9XYZ`.
    Dx,
    /// The contest scene at a poor SNR, so that doubtful characters and runner-ups appear.
    Weak,
    /// An RTTY contest exchange (45.45 Bd, 170 Hz) at a moderate SNR; the window starts in RTTY mode.
    Rtty,
}

impl DemoName {
    /// The contest of the scene and the kind of its exchange: the contest scene is a CQ WW CW
    /// run (the exchange `5NN 15` is RST and CQ zone), so the window shows the rules line and
    /// the zone field. Other scenes have no contest.
    pub fn contest(self) -> Option<(&'static str, crate::settings::ExchangeChoice)> {
        match self {
            DemoName::Contest => Some(("cqww-cw", crate::settings::ExchangeChoice::Zone)),
            _ => None,
        }
    }

    /// Parses a name; the error lists the valid ones.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "ragchew" => Ok(DemoName::Ragchew),
            "contest" => Ok(DemoName::Contest),
            "dx" => Ok(DemoName::Dx),
            "weak" => Ok(DemoName::Weak),
            "rtty" => Ok(DemoName::Rtty),
            other => Err(format!(
                "unknown demo '{other}'; valid names: {}",
                DEMO_NAMES.join(", ")
            )),
        }
    }
}

/// Command-line options of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    /// `--demo <name>`.
    pub demo: Option<DemoName>,
    /// `--open <wav>`: play this file as the scene (instead of `--demo`); the window runs like a demo (temporary settings),
    /// so that the program can play the same scene WAVs as the page.
    pub open: Option<PathBuf>,
    /// `--ears <file>`: this IQ recording is the SDR in the background of the scene (FUNC2.12, for the screenshots; the scene then runs in real
    /// time).
    pub ears: Option<PathBuf>,
    /// `--rig <host:port>`: the radio of the scene is this `rigctld` (for the screenshots).
    pub rig: Option<String>,
    /// `--iq <file>`: open this IQ recording in the panel of the scene window (T43.2, for the screenshots; the scene goes on
    /// behind it so that the window runs for the shot).
    pub iq: Option<PathBuf>,
    /// `--iq-center <text>`: what is typed in the field of the centre frequency of that recording (for the screenshots).
    pub iq_center: Option<String>,
    /// `--iq-view T0:T1:F0:F1`: the rectangle of the wide-band view (seconds from the start, baseband kHz; for the screenshots).
    pub iq_view: Option<[f64; 4]>,
    /// `--iq-plane mean|peak`: the plane of the wide-band view (for the screenshots).
    pub iq_plane: Option<String>,
    /// `--iq-cursor S`: the cursor of the wide-band view, seconds (for the screenshots).
    pub iq_cursor: Option<f64>,
    /// `--iq-info open|closed`: the window with the data of the file (for the screenshots; open by default).
    pub iq_info: Option<bool>,
    /// `--iq-wait P`: the screenshot is taken when the index is P percent built (0 to 99); without it, when it is built and any detail is in.
    pub iq_wait: Option<f64>,
    /// `--iq-decode [FROM TO]` is `--iq-decode`: the decoding starts by itself (the whole recording) and the screenshot waits for it, then plays it to the end (for the screenshots).
    pub iq_decode: bool,
    /// `--my-call <CALL>`: the operator's callsign of the scene window (demo and `--open` only; never written to the settings).
    pub my_call: Option<String>,
    /// `--demo-seconds N`: capture the window after N seconds of stream time.
    pub demo_seconds: Option<f64>,
    /// `--shot <file.ppm>`: where the capture goes.
    pub shot: Option<PathBuf>,
    /// `--size WxH`: inner window size in points.
    pub size: Option<[f32; 2]>,
    /// `--theme dark|light|system`: palette of the demo window.
    pub theme: Option<String>,
    /// `--wf-look <id>`: the look of the waterfall (`classic`, ..., `ridges`; T39.22, for the screenshots).
    pub wf_look: Option<String>,
    /// `--wf-orient vertical|horizontal`: the direction of the waterfall.
    pub wf_orient: Option<String>,
    /// `--wf-span full|wide|cw`: the span of the waterfall (T39.61, for the screenshots).
    pub wf_span: Option<String>,
    /// `--wf-view LO:HI`: a zoomed view of the waterfall, Hz, with `--band` of the picture of the band, radio Hz (FUNC8, for the screenshots).
    pub wf_view: Option<(f64, f64)>,
    /// `--tone-hz F`: the tuning of the one-signal view (T39.61, for the screenshots).
    pub tone_hz: Option<f64>,
    /// `--try-tone F`: types this tone into the frequency field once the window is up, as a person would (T39.61, for the
    /// screenshot of the note about a refused tone).
    pub try_tone: Option<f64>,
    /// `--wf-anim calm|live|crt`: one of the ready sets of the animation options (T39.22).
    pub wf_anim: Option<String>,
    /// `--wf-px N`: the height of the waterfall panel, points (60-400; the screenshots of the looks).
    pub wf_px: Option<f32>,
    /// `--wf-panel`: the settings panel of the waterfall is open (T39.23, for the screenshots).
    pub wf_panel: bool,
    /// `--settings-json <json>`: fields of the settings of the scene window, e.g. `{"context": false}` (T67.7, for the screenshots of the
    /// switches that depend on them; never written to the settings).
    pub settings_json: Option<String>,
    /// `--tutorial-step N` (with `--tutorial`): the step the tutorial opens at, 1 to 8 (T39.24, T39.53, for the screenshots).
    pub tutorial_step: Option<usize>,
    /// `--workspace ragchew|contest|dx|learn`: the work area of the demo window.
    pub workspace: Option<crate::workspace::Workspace>,
    /// `--lang <code>`: the language of the demo window (any of the sixteen).
    pub lang: Option<String>,
    /// `--exchange zone|serial|any`: the exchange of the Contest area (it replaces the contest of the catalogue, RU-19).
    pub exchange: Option<crate::settings::ExchangeChoice>,
    /// `--mode single|multi`: the channel mode of the scene window (RU-19).
    pub mode: Option<crate::models::ModeChoice>,
    /// `--per-channel`: the cards per channel on (they show in the many-signals mode, RU-19).
    pub per_channel: bool,
    /// The callers of the DX station are read (FUNC3.4, for screenshots).
    pub dx_listen: bool,
    /// `--rolling`: "revise as it goes" is on in the scene window (M48, T48.5, for the screenshots; never written to the settings).
    pub rolling: bool,
    /// `--forecast`: the forecast of the end of a QSO on the Radar card is on in the scene window (M50, T50.5, for the screenshots; never
    /// written to the settings).
    pub forecast: bool,
    /// `--film`: the window of "Replay of the DX" opens two seconds of stream before the shot (FUNC5.5; for screenshots).
    pub film: bool,
    /// `--magnify`: "Magic selection" opens three seconds of stream before the shot with the last 6 s round the tuning, read and played
    /// (M50, T50.7, for the screenshots).
    pub magnify: bool,
    /// `--cq-place`: the panel "A place for CQ" is open (FUNC4.3, for the screenshots).
    pub cq_place: bool,
    /// `--learn a,b,...`: the settings of the Learn area of the scene window (T49.19, for the screenshots; never written to the settings):
    /// `chars`, `blind`, `nomask`, `quiz`, `monitor`, `auto`, `slow` (a replay at 50 %), `nokeybar`, `notrace`, `nohand`, `fold` (the Stations card folded, T49.22; since T56.7 it is the default), `stations` (the Stations card open), `sound` and `aids` (the panels "Sound" and "Hints" open, T56.7), and the acts done
    /// two seconds of stream before the shot: `replay` (the last 5 s again), `loop` (a loop of the last 5 s).
    pub learn: Vec<String>,
    /// `--compact`: start the demo in the bar mode.
    pub compact: bool,
    /// `--sdr`: the scene is the demo SDR receiver (a simulated receiver in real time; T44.10, for the screenshots).
    pub sdr: bool,
    /// `--band`: the scene is the demo SDR in the band mode (T44.11, for the screenshots).
    pub band: bool,
    /// `--open-settings <tab>`: open the settings window on this tab (for screenshots).
    pub open_settings: Option<crate::settings_ui::SettingsTab>,
    /// `--open-advanced`: the "Advanced" sections of the settings start open (for screenshots).
    pub open_advanced: bool,
    /// `--tutorial`: open the first-run tutorial (for screenshots; needs `--demo`, as it is a
    /// window of the demo run).
    pub tutorial: bool,
}

impl Args {
    /// True when the window plays a scene (`--demo` or `--open`): temporary settings, no stored window position.
    pub fn is_scene(&self) -> bool {
        self.demo.is_some() || self.open.is_some() || self.sdr || self.band
    }
}

/// The words of `--learn` (T49.19).
pub const LEARN_WORDS: [&str; 17] = [
    "chars", "blind", "nomask", "quiz", "monitor", "auto", "slow", "nokeybar", "notrace", "nohand",
    "replay", "loop", "fold", "farns", "stations", "sound", "aids",
];

/// Parses the arguments after the program name. `--self-check` is handled before this.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "--demo" => out.demo = Some(DemoName::parse(&value("--demo")?)?),
            "--demo-seconds" => {
                let v: f64 = value("--demo-seconds")?
                    .parse()
                    .map_err(|_| "--demo-seconds needs a number".to_string())?;
                if !(v.is_finite() && v > 0.0) {
                    return Err("--demo-seconds must be positive".into());
                }
                out.demo_seconds = Some(v);
            }
            "--open" => out.open = Some(PathBuf::from(value("--open")?)),
            "--ears" => out.ears = Some(PathBuf::from(value("--ears")?)),
            "--rig" => out.rig = Some(value("--rig")?),
            "--iq" => out.iq = Some(PathBuf::from(value("--iq")?)),
            "--iq-center" => out.iq_center = Some(value("--iq-center")?),
            "--iq-view" => {
                let v = value("--iq-view")?;
                let n: Vec<f64> = v.split(':').filter_map(|p| p.parse().ok()).collect();
                if n.len() != 4 || n.iter().any(|x| !x.is_finite()) {
                    return Err(format!("--iq-view needs T0:T1:F0:F1, got '{v}'"));
                }
                out.iq_view = Some([n[0], n[1], n[2] * 1000.0, n[3] * 1000.0]);
            }
            "--iq-plane" => {
                let v = value("--iq-plane")?;
                if v != "mean" && v != "peak" {
                    return Err(format!("--iq-plane needs mean or peak, got '{v}'"));
                }
                out.iq_plane = Some(v);
            }
            "--iq-cursor" => {
                out.iq_cursor = Some(
                    value("--iq-cursor")?
                        .parse()
                        .map_err(|_| "--iq-cursor needs a number".to_string())?,
                )
            }
            "--iq-info" => {
                out.iq_info = Some(match value("--iq-info")?.as_str() {
                    "open" => true,
                    "closed" => false,
                    v => return Err(format!("--iq-info needs open or closed, got '{v}'")),
                })
            }
            "--iq-decode" => out.iq_decode = true,
            "--iq-wait" => {
                out.iq_wait = Some(
                    value("--iq-wait")?
                        .parse()
                        .map_err(|_| "--iq-wait needs a number".to_string())?,
                )
            }
            "--my-call" => {
                let v = value("--my-call")?.trim().to_ascii_uppercase();
                if v.is_empty()
                    || v.len() > 16
                    || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '/')
                {
                    return Err(format!("--my-call needs a callsign, got '{v}'"));
                }
                out.my_call = Some(v);
            }
            "--shot" => out.shot = Some(PathBuf::from(value("--shot")?)),
            "--exchange" => {
                let v = value("--exchange")?;
                out.exchange = Some(match v.as_str() {
                    "zone" => crate::settings::ExchangeChoice::Zone,
                    "serial" => crate::settings::ExchangeChoice::Serial,
                    "any" => crate::settings::ExchangeChoice::Any,
                    _ => return Err(format!("unknown exchange '{v}' (zone, serial, any)")),
                });
            }
            "--mode" => {
                let v = value("--mode")?;
                out.mode = Some(match v.as_str() {
                    "single" => crate::models::ModeChoice::Single,
                    "multi" => crate::models::ModeChoice::Multi,
                    _ => return Err(format!("unknown mode '{v}' (single, multi)")),
                });
            }
            "--settings-json" => out.settings_json = Some(value("--settings-json")?),
            "--per-channel" => out.per_channel = true,
            "--dx-listen" => out.dx_listen = true,
            "--rolling" => out.rolling = true,
            "--forecast" => out.forecast = true,
            "--magnify" => out.magnify = true,
            "--cq-place" => out.cq_place = true,
            "--film" => out.film = true,
            "--learn" => {
                let v = value("--learn")?;
                for w in v.split(',').filter(|w| !w.is_empty()) {
                    if !LEARN_WORDS.contains(&w) {
                        return Err(format!(
                            "unknown --learn word '{w}' ({})",
                            LEARN_WORDS.join(", ")
                        ));
                    }
                    out.learn.push(w.to_string());
                }
            }
            "--compact" => out.compact = true,
            "--sdr" => out.sdr = true,
            "--band" => out.band = true,
            "--open-advanced" => out.open_advanced = true,
            "--tutorial" => out.tutorial = true,
            "--lang" => {
                let v = value("--lang")?;
                let Some(l) = crate::strings::Lang::from_locale(&v) else {
                    let codes: Vec<&str> =
                        crate::strings::Lang::ALL.iter().map(|l| l.code()).collect();
                    return Err(format!("unknown language '{v}' ({})", codes.join(", ")));
                };
                out.lang = Some(l.code().to_string());
            }
            "--workspace" => {
                let v = value("--workspace")?;
                if !["ragchew", "contest", "dx", "learn"].contains(&v.as_str()) {
                    return Err(format!(
                        "unknown workspace '{v}' (ragchew, contest, dx, learn)"
                    ));
                }
                out.workspace = Some(crate::workspace::Workspace::parse(&v));
            }
            "--theme" => out.theme = Some(value("--theme")?),
            "--wf-look" => out.wf_look = Some(value("--wf-look")?),
            "--wf-orient" => {
                let v = value("--wf-orient")?;
                if v != "vertical" && v != "horizontal" {
                    return Err(format!("unknown direction '{v}' (vertical, horizontal)"));
                }
                out.wf_orient = Some(v);
            }
            "--wf-span" => {
                let v = value("--wf-span")?;
                if !cw_engine::waterfall::SPAN_NAMES.contains(&v.as_str()) {
                    return Err(format!("unknown span '{v}' (full, wide, cw)"));
                }
                out.wf_span = Some(v);
            }
            "--wf-view" => {
                let v = value("--wf-view")?;
                let hz = v.split_once(':').and_then(|(lo, hi)| {
                    let hz: (f64, f64) = (lo.parse().ok()?, hi.parse().ok()?);
                    (hz.0 < hz.1).then_some(hz)
                });
                out.wf_view = Some(hz.ok_or(format!("--wf-view needs LO:HI in Hz, got '{v}'"))?);
            }
            "--tone-hz" | "--try-tone" => {
                let v: f64 = value(a)?
                    .parse()
                    .map_err(|_| format!("{a} needs a number"))?;
                if !v.is_finite() {
                    return Err(format!("{a} needs a finite number"));
                }
                if a == "--tone-hz" {
                    out.tone_hz = Some(v);
                } else {
                    out.try_tone = Some(v);
                }
            }
            "--wf-panel" => out.wf_panel = true,
            "--tutorial-step" => {
                let v: usize = value("--tutorial-step")?
                    .parse()
                    .map_err(|_| "--tutorial-step needs a number".to_string())?;
                out.tutorial_step = Some(v.clamp(1, crate::tutorial::STEPS));
            }
            "--wf-px" => {
                let v: f32 = value("--wf-px")?
                    .parse()
                    .map_err(|_| "--wf-px needs a number".to_string())?;
                out.wf_px = Some(v.clamp(60.0, 400.0));
            }
            "--wf-anim" => {
                let v = value("--wf-anim")?;
                if !["calm", "live", "crt"].contains(&v.as_str()) {
                    return Err(format!("unknown set '{v}' (calm, live, crt)"));
                }
                out.wf_anim = Some(v);
            }
            "--open-settings" => {
                let v = value("--open-settings")?;
                out.open_settings = Some(
                    crate::settings_ui::SettingsTab::parse(&v)
                        .ok_or_else(|| format!("unknown settings tab '{v}'"))?,
                );
            }
            "--size" => out.size = Some(parse_size(&value("--size")?)?),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if out.demo_seconds.is_some() != out.shot.is_some() {
        return Err("--demo-seconds and --shot go together".into());
    }
    if out.demo.is_some() && out.open.is_some() {
        return Err("--demo and --open exclude each other".into());
    }
    if out.compact && !out.is_scene() {
        return Err("--compact needs --demo or --open".into());
    }
    if out.shot.is_some() && !out.is_scene() {
        return Err("--shot needs --demo or --open".into());
    }
    if out.tutorial && !out.is_scene() {
        return Err("--tutorial needs --demo or --open".into());
    }
    if (out.exchange.is_some() || out.mode.is_some() || out.per_channel || out.dx_listen)
        && !out.is_scene()
    {
        return Err(
            "--exchange, --mode, --per-channel and --dx-listen need --demo or --open".into(),
        );
    }
    if out.rolling && !out.is_scene() {
        return Err("--rolling needs --demo or --open".into());
    }
    if out.film && !out.is_scene() {
        return Err("--film needs --demo or --open".into());
    }
    if out.magnify && !out.is_scene() {
        return Err("--magnify needs --demo or --open".into());
    }
    if out.forecast && !out.is_scene() {
        return Err("--forecast needs --demo or --open".into());
    }
    if out.my_call.is_some() && !out.is_scene() {
        return Err("--my-call needs --demo or --open".into());
    }
    if out.iq.is_some() && !out.is_scene() {
        return Err("--iq needs --demo or --open".into());
    }
    if out.iq_center.is_some() && out.iq.is_none() {
        return Err("--iq-center needs --iq".into());
    }
    if (out.iq_view.is_some()
        || out.iq_plane.is_some()
        || out.iq_cursor.is_some()
        || out.iq_info.is_some()
        || out.iq_wait.is_some()
        || out.iq_decode)
        && out.iq.is_none()
    {
        return Err(
            "--iq-view, --iq-plane, --iq-cursor, --iq-info, --iq-wait and --iq-decode need --iq"
                .into(),
        );
    }
    Ok(out)
}

/// Parses `WxH` (for example `900x600`) into a window size.
pub fn parse_size(s: &str) -> Result<[f32; 2], String> {
    let bad = || format!("--size needs WIDTHxHEIGHT, got '{s}'");
    let (w, h) = s.split_once('x').ok_or_else(bad)?;
    let w: f32 = w.parse().map_err(|_| bad())?;
    let h: f32 = h.parse().map_err(|_| bad())?;
    if !(w.is_finite() && h.is_finite() && w >= 320.0 && h >= 80.0) {
        return Err(bad());
    }
    Ok([w, h])
}

/// One transmission of a scene.
struct Segment {
    text: &'static str,
    wpm: f64,
    snr_db: f64,
    /// Silence after the transmission, seconds.
    gap_s: f64,
}

const fn seg(text: &'static str, wpm: f64, gap_s: f64) -> Segment {
    Segment {
        text,
        wpm,
        snr_db: 14.0,
        gap_s,
    }
}

fn segments(name: DemoName) -> Vec<Segment> {
    match name {
        // rendered by `rtty_audio`, not from CW segments
        DemoName::Rtty => Vec::new(),
        DemoName::Ragchew => vec![
            seg("CQ CQ DE DL1ABC DL1ABC K", 20.0, 5.0),
            seg("DL1ABC DE G3XYZ G3XYZ KN", 20.0, 4.5),
            seg(
                "G3XYZ DE DL1ABC GM OM TKS FER CALL UR RST 579 579 NAME HANS HANS QTH BERLIN HW CPY BK",
                20.0,
                5.5,
            ),
            seg(
                "DL1ABC DE G3XYZ R HANS TKS FB RST 599 599 NAME TOM TOM QTH LONDON BK",
                20.0,
                4.5,
            ),
            seg("R TOM FB UR RIG IS ICOM 7300 PWR 100W ANT DIPOLE WX SUNNY BK", 20.0, 5.0),
            seg("DL1ABC DE G3XYZ 73 ES CU AGN SK", 20.0, 4.0),
        ],
        DemoName::Contest | DemoName::Weak => vec![
            // CQ WW: DL and EA are CQ zone 14, OK and S5 zone 15. The one wrong zone of the scene is deliberate: DL1ABC sends 15 to
            // S52AB, so that the demo shows the zone warning
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("OK1ABC", 30.0, 3.2),
            seg("OK1ABC 5NN 14", 30.0, 3.4),
            seg("R 5NN 15 TU", 30.0, 3.3),
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("S52AB", 30.0, 3.2),
            seg("S52AB 5NN 15", 30.0, 3.4),
            seg("TU 5NN 15", 30.0, 3.3),
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("EA3XYZ", 30.0, 3.2),
            seg("EA3XYZ 5NN 14", 30.0, 3.4),
            seg("R 5NN 14 TU", 30.0, 3.3),
        ],
        DemoName::Dx => vec![
            seg("CQ DX CQ DX DE ZL7DX ZL7DX K", 24.0, 4.6),
            seg("UP 2 ZL7DX", 24.0, 4.6),
            seg("JA1ABC 5NN TU", 24.0, 4.6),
            seg("K3ABC 5NN", 24.0, 4.6),
            seg("DL5XX 5NN TU", 24.0, 4.6),
            seg("UP 2 ZL7DX", 24.0, 4.6),
            seg("SP9? ", 24.0, 4.6),
            seg("SP9XYZ 5NN", 24.0, 4.6),
            seg("TU", 24.0, 4.6),
        ],
    }
}

/// Renders a scene to 8 kHz mono samples; deterministic (fixed seeds). A noise-only lead-in of
/// five seconds comes first, each transmission is followed by its gap.
pub fn demo_audio(name: DemoName) -> Vec<f32> {
    if name == DemoName::Rtty {
        return rtty_audio();
    }
    let mut out = Vec::new();
    // noise only first: the decoder needs a few seconds to lock on, and the first call must not
    // be cut off
    let mut texts: Vec<Option<&Segment>> = vec![None];
    let segs = segments(name);
    texts.extend(segs.iter().map(Some));
    for (i, seg) in texts.iter().enumerate() {
        let snr_shift = if name == DemoName::Weak { -19.0 } else { 0.0 };
        let (text, wpm, snr_db, gap_s, min_s) = match seg {
            Some(s) => (s.text, s.wpm, s.snr_db + snr_shift, s.gap_s, 0.0),
            None => ("", 20.0, 14.0, 0.0, 5.0),
        };
        let sc = Scenario {
            seed: DEMO_SEED + i as u64,
            lead_in_s: 0.0,
            lead_out_s: gap_s,
            min_content_s: min_s,
            primary: Station {
                text: text.to_string(),
                fist: Fist::machine(wpm),
                tx: TxParams::clean(DEMO_FREQ_HZ),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db,
            qrm: Vec::new(),
            qrn: Vec::new(),
            carriers: Vec::new(),
            rx: RxParams {
                filter: None,
                agc: None,
                out_rms_dbfs: Some(-20.0),
            },
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        let (samples, _) = render(&sc);
        out.extend(samples);
    }
    out
}

/// The transmissions of the RTTY scene (one over each), as the macros of an RTTY contest program send them: every one is framed
/// by a carriage return and a line feed, so the text breaks into lines and each line has the time of its own, as on the band
///.
pub const RTTY_OVERS: [&str; 7] = [
    "CQ TEST DE SP9ABC SP9ABC K",
    "SP9ABC DE DL1XYZ 599 14 14 K",
    "DL1XYZ DE SP9ABC 599 15 15 K",
    "TU DL1XYZ",
    "CQ TEST DE DL1XYZ DL1XYZ K",
    "SP9ABC DE DL1XYZ 599 14 14 K",
    "TU",
];

/// The RTTY scene: the overs of [`RTTY_OVERS`] one after the other at the default tuning (centre 2210 Hz), 10 dB SNR, a pause
/// of about four seconds between them (so that the text view starts a paragraph with its own time at each).
fn rtty_audio() -> Vec<f32> {
    use cw_sim::rtty::{render, RttyScenario};
    let mut out = Vec::new();
    for (i, text) in RTTY_OVERS.iter().enumerate() {
        let mut sc = RttyScenario::clean(text, DEMO_SEED.wrapping_add(i as u64));
        sc.snr_db = Some(10.0);
        sc.tx.crlf = true;
        sc.tx.lead_s = 2.0;
        sc.tx.tail_s = 2.0;
        if let Ok((samples, _)) = render(&sc) {
            out.extend(samples);
        }
    }
    out
}

/// Samples from memory at `speed` times real time; never reports "finished", so the window
/// stays alive after the scene ends (the screenshot needs it).
pub struct DemoSource {
    samples: Vec<f32>,
    pos: usize,
    started: Option<Instant>,
    speed: f64,
    rate: u32,
}

impl DemoSource {
    /// A source of `samples` at `rate` Hz; `speed` = 1.0 is real time.
    pub fn with_rate(samples: Vec<f32>, speed: f64, rate: u32) -> Self {
        DemoSource {
            samples,
            pos: 0,
            started: None,
            speed: speed.max(0.1),
            rate: rate.max(1),
        }
    }
}

impl AudioSource for DemoSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let started = *self.started.get_or_insert_with(Instant::now);
        let due = (started.elapsed().as_secs_f64() * self.speed * f64::from(self.rate)) as usize;
        let n = (self.samples.len() - self.pos)
            .min(due.saturating_sub(self.pos))
            .min(buf.len());
        buf[..n].copy_from_slice(&self.samples[self.pos..self.pos + n]);
        self.pos += n;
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

/// Encodes an RGB image as a binary PPM (`P6`): the header `P6\n<w> <h>\n255\n` and then
/// `w * h` pixels of three bytes (red, green, blue), row by row from the top. No crate is
/// needed for it; `convert` or `pnmtopng` turn it into PNG.
pub fn encode_ppm(width: usize, height: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    out.extend_from_slice(rgb);
    out
}

/// Writes a captured image (RGBA pixels, alpha dropped) to `path` as PPM.
pub fn write_ppm(path: &Path, image: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = image.size;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in &image.pixels {
        rgb.extend_from_slice(&[p.r(), p.g(), p.b()]);
    }
    std::fs::write(path, encode_ppm(w, h, &rgb))
}

/// What the screenshots set in the wide-band view of an IQ file (the options `--iq-view` and the others).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WidePreset {
    /// `[t0, t1, f0, f1]`, seconds and baseband Hz.
    pub view: Option<[f64; 4]>,
    /// Peaks instead of the mean.
    pub peak: bool,
    /// The cursor, seconds.
    pub cursor: Option<f64>,
    /// The window with the data of the file is open (`None`: as it starts: open only for a file that does not say its centre frequency).
    pub info_open: Option<bool>,
    /// The shot waits for this percent of the build (`None`: for the whole build).
    pub wait_pct: Option<f64>,
    /// The decoding of the whole recording starts by itself, the shot waits for it and plays it to the end.
    pub decode: bool,
}

/// True when the screenshot should be requested: the stream reached `seconds`, or (when the
/// stream stalls, e.g. the scene is shorter) the wall clock has run for twice as long as the
/// scene needs at `SHOT_SPEED` plus a margin.
pub fn shot_due(stream_s: f64, seconds: f64, wall_s: f64) -> bool {
    stream_s >= seconds || wall_s >= 2.0 * seconds / SHOT_SPEED + 8.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn arguments_are_parsed() {
        let a = parse_args(&s(&[
            "--demo",
            "contest",
            "--demo-seconds",
            "40",
            "--shot",
            "a.ppm",
            "--size",
            "900x600",
        ]))
        .unwrap();
        assert_eq!(a.demo, Some(DemoName::Contest));
        assert_eq!(a.demo_seconds, Some(40.0));
        assert_eq!(a.shot, Some(PathBuf::from("a.ppm")));
        assert_eq!(a.size, Some([900.0, 600.0]));
        assert_eq!(parse_args(&[]).unwrap(), Args::default());
        let c = parse_args(&s(&["--demo", "dx", "--compact"])).unwrap();
        assert!(c.compact);
        assert!(parse_args(&s(&["--compact"])).is_err());
        let v = parse_args(&s(&["--demo", "dx", "--wf-view", "560:760"])).unwrap();
        assert_eq!(v.wf_view, Some((560.0, 760.0)));
        assert!(parse_args(&s(&["--demo", "dx", "--wf-view", "760:560"])).is_err());
        let w = parse_args(&s(&["--demo", "dx", "--workspace", "contest"])).unwrap();
        assert_eq!(w.workspace, Some(crate::workspace::Workspace::Contest));
        assert!(parse_args(&s(&["--workspace", "x"])).is_err());
        // the settings of the Learn area for the screenshots (T49.19)
        let l = parse_args(&s(&["--demo", "dx", "--learn", "blind,loop"])).unwrap();
        assert_eq!(l.learn, vec!["blind".to_string(), "loop".to_string()]);
        assert!(parse_args(&s(&["--demo", "dx", "--learn", "blind,x"])).is_err());
        // the first-run window for screenshots, in a demo run only
        let t = parse_args(&s(&["--demo", "dx", "--tutorial"])).unwrap();
        assert!(t.tutorial && !Args::default().tutorial);
        assert!(parse_args(&s(&["--tutorial"])).is_err());
        // RU-19: the exchange, the mode and the cards per channel of a scene window
        let x = parse_args(&s(&[
            "--demo",
            "contest",
            "--exchange",
            "serial",
            "--mode",
            "multi",
            "--per-channel",
        ]))
        .unwrap();
        assert_eq!(x.exchange, Some(crate::settings::ExchangeChoice::Serial));
        assert_eq!(x.mode, Some(crate::models::ModeChoice::Multi));
        assert!(x.per_channel);
        assert!(
            !x.dx_listen
                && parse_args(&s(&["--demo", "dx", "--dx-listen"]))
                    .unwrap()
                    .dx_listen
        );
        assert!(parse_args(&s(&["--demo", "dx", "--exchange", "nope"])).is_err());
        assert!(parse_args(&s(&["--demo", "dx", "--mode", "rtty"])).is_err());
        assert!(parse_args(&s(&["--per-channel"])).is_err());
        // T67.7: fields of the settings of a scene window
        assert_eq!(
            parse_args(&s(&[
                "--demo",
                "ragchew",
                "--settings-json",
                r#"{"context":false}"#
            ]))
            .unwrap()
            .settings_json
            .as_deref(),
            Some(r#"{"context":false}"#)
        );
        assert!(parse_args(&s(&["--demo", "ragchew"]))
            .unwrap()
            .settings_json
            .is_none());
        assert!(parse_args(&s(&["--demo", "ragchew", "--settings-json"])).is_err());
        // T48.5: "revise as it goes" in a scene window
        assert!(
            parse_args(&s(&["--demo", "ragchew", "--rolling"]))
                .unwrap()
                .rolling
        );
        assert!(!parse_args(&s(&["--demo", "ragchew"])).unwrap().rolling);
        assert!(parse_args(&s(&["--rolling"])).is_err());
        // T50.5: the forecast of the end of a QSO in a scene window
        assert!(
            parse_args(&s(&["--demo", "contest", "--forecast"]))
                .unwrap()
                .forecast
        );
        assert!(!parse_args(&s(&["--demo", "contest"])).unwrap().forecast);
        assert!(parse_args(&s(&["--forecast"])).is_err());
        // T50.7: "Magic selection" opened for a screenshot
        assert!(
            parse_args(&s(&["--demo", "contest", "--magnify"]))
                .unwrap()
                .magnify
        );
        assert!(parse_args(&s(&["--magnify"])).is_err());
        let film = parse_args(&s(&["--demo", "dx", "--film"]));
        assert!(film.is_ok_and(|a| a.film));
        assert!(parse_args(&s(&["--film"])).is_err());
    }

    #[test]
    fn open_and_my_call_play_a_file_as_a_scene() {
        let a = parse_args(&s(&[
            "--open",
            "scene.wav",
            "--my-call",
            "sp9xyz/p",
            "--lang",
            "de",
        ]))
        .unwrap();
        assert_eq!(a.open, Some(PathBuf::from("scene.wav")));
        assert_eq!(a.my_call.as_deref(), Some("SP9XYZ/P"));
        assert!(a.is_scene() && a.demo.is_none());
        // the scene options work with a file as with a demo
        let c = parse_args(&s(&[
            "--open",
            "x.wav",
            "--compact",
            "--shot",
            "a.ppm",
            "--demo-seconds",
            "9",
        ]))
        .unwrap();
        assert!(c.compact && c.shot.is_some());
        assert!(!Args::default().is_scene());
        // errors: both sources, a scene option alone, a missing value, a bad callsign
        assert!(parse_args(&s(&["--open", "x.wav", "--demo", "dx"])).is_err());
        assert!(parse_args(&s(&["--my-call", "SP9XYZ"])).is_err());
        assert!(parse_args(&s(&["--open"])).is_err());
        // the IQ panel of the screenshots
        let q = parse_args(&s(&["--demo", "dx", "--iq", "band.wav"])).unwrap();
        assert_eq!(q.iq, Some(PathBuf::from("band.wav")));
        assert!(parse_args(&s(&["--iq", "band.wav"])).is_err());
        let q = parse_args(&s(&[
            "--demo",
            "dx",
            "--iq",
            "b.wav",
            "--iq-center",
            "3528000",
        ]))
        .unwrap();
        assert_eq!(q.iq_center.as_deref(), Some("3528000"));
        assert!(parse_args(&s(&["--demo", "dx", "--iq-center", "7048"])).is_err());
        assert!(parse_args(&s(&["--open", "x.wav", "--my-call", "SP 9"])).is_err());
        assert!(parse_args(&s(&["--open", "x.wav", "--my-call", ""])).is_err());
        let d = parse_args(&s(&["--demo", "dx", "--my-call", "DL1ABC"])).unwrap();
        assert_eq!(d.my_call.as_deref(), Some("DL1ABC"));
    }

    #[test]
    fn a_source_at_another_rate_plays_at_that_rate() {
        let mut src = DemoSource::with_rate(vec![0.5; 44_100], 1000.0, 44_100);
        let mut buf = vec![0.0; 50_000];
        // the clock starts at the first read (on Windows `Instant` ticks in 100 ns, so that read may give nothing)
        let first = src.read(&mut buf);
        std::thread::sleep(std::time::Duration::from_millis(5));
        // 5 ms at speed 1000 and 44.1 kHz is 220 500 samples due: all 44 100 are played, never more
        let n = first + src.read(&mut buf);
        assert_eq!(n, 44_100);
    }

    #[test]
    fn the_contest_scene_is_a_real_contest_of_the_catalog() {
        let (id, ex) = DemoName::Contest.contest().unwrap();
        assert_eq!(id, "cqww-cw");
        assert_eq!(ex, crate::settings::ExchangeChoice::Zone);
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let cat = crate::settings::load_catalogue(None, &root).unwrap();
        assert!(cat.get(id).is_some(), "the id is in the catalog");
        for other in [
            DemoName::Ragchew,
            DemoName::Dx,
            DemoName::Weak,
            DemoName::Rtty,
        ] {
            assert!(other.contest().is_none());
        }
    }

    #[test]
    fn unknown_demo_lists_the_names() {
        let e = parse_args(&s(&["--demo", "nope"])).unwrap_err();
        for n in DEMO_NAMES {
            assert!(e.contains(n), "{e}");
        }
        assert!(parse_args(&s(&["--bogus"])).is_err());
        assert!(parse_args(&s(&["--demo"])).is_err());
        assert!(parse_args(&s(&["--demo", "dx", "--demo-seconds", "0", "--shot", "x"])).is_err());
        assert!(parse_args(&s(&["--demo", "dx", "--demo-seconds", "5"])).is_err());
        assert!(parse_args(&s(&["--shot", "x.ppm"])).is_err());
        assert!(parse_size("10x10").is_err());
        assert!(parse_size("900").is_err());
    }

    #[test]
    fn every_scene_is_deterministic() {
        for n in [
            DemoName::Ragchew,
            DemoName::Contest,
            DemoName::Dx,
            DemoName::Weak,
            DemoName::Rtty,
        ] {
            let a = demo_audio(n);
            let b = demo_audio(n);
            assert!(a.len() > 20 * DEMO_RATE as usize, "{n:?} is too short");
            assert!(
                a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()) && a.len() == b.len()
            );
        }
    }

    #[test]
    fn the_rtty_scene_breaks_into_lines_like_the_band() {
        // every over is framed by CR LF: the decoder sees a line break for each, and the overs are told apart in time
        use cw_rtty::{config::RttyConfig, decoder::decode_clip, demod::Decision};
        let audio = demo_audio(DemoName::Rtty);
        let (chars, _) = decode_clip(&audio, &RttyConfig::default(), Decision::Atc).unwrap();
        let breaks: Vec<f64> = chars
            .iter()
            .filter_map(|c| c.decoded())
            .filter(|d| d.line_break)
            .map(|d| d.time_s)
            .collect();
        assert!(
            breaks.len() >= RTTY_OVERS.len(),
            "{} line breaks for {} overs",
            breaks.len(),
            RTTY_OVERS.len()
        );
        // the pauses between the overs are longer than the gap that starts a paragraph of the text
        let gaps = breaks.windows(2).filter(|w| w[1] - w[0] > 3.0).count();
        assert!(
            gaps >= RTTY_OVERS.len() - 2,
            "{gaps} paragraph gaps in {breaks:?}"
        );
    }

    #[test]
    fn ppm_of_a_two_by_two_image() {
        let rgb = [255, 0, 0, 0, 255, 0, 0, 0, 255, 1, 2, 3];
        let ppm = encode_ppm(2, 2, &rgb);
        let mut want = b"P6\n2 2\n255\n".to_vec();
        want.extend_from_slice(&rgb);
        assert_eq!(ppm, want);
        let img = egui::ColorImage::new(
            [2, 2],
            vec![
                egui::Color32::from_rgb(255, 0, 0),
                egui::Color32::from_rgb(0, 255, 0),
                egui::Color32::from_rgb(0, 0, 255),
                egui::Color32::from_rgb(1, 2, 3),
            ],
        );
        let path = cw_testkit::temp_dir().join(format!("cw-app-ppm-{}.ppm", std::process::id()));
        write_ppm(&path, &img).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), want);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn demo_source_is_paced_and_never_finishes() {
        let mut src = DemoSource::with_rate(vec![0.5; 16_000], 1000.0, DEMO_RATE);
        let mut buf = vec![0.0f32; 4096];
        let mut got = 0;
        for _ in 0..200 {
            got += src.read(&mut buf);
            if got >= 16_000 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(got, 16_000);
        assert_eq!(src.read(&mut buf), 0);
        assert!(!src.is_finished());
    }

    #[test]
    fn shot_is_due_by_stream_time_or_by_the_fallback_clock() {
        assert!(!shot_due(10.0, 40.0, 1.0));
        assert!(shot_due(40.0, 40.0, 1.0));
        assert!(shot_due(5.0, 40.0, 100.0));
    }
}
