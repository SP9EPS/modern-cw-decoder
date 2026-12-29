//! Engine options shared by `decode` and `listen`.

use anyhow::{bail, Context, Result};
use clap::{Args, ValueEnum};
use cw_core::decoder::{ProsignFallback, ProsignRule};
use cw_engine::{
    ContextConfig, ContextProfile, CopyGuardConfig, DecoderKind, Engine, EngineConfig, Mode,
    QrnCond, QrnFeature, QrnGuardConfig, SecondOpinion,
};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The rule `bench` applies to every engine it builds (set once by `bench` from its flags, so the
/// many suites need no extra parameter); `None` = off.
static BENCH_PROSIGN_RULE: Mutex<Option<ProsignRule>> = Mutex::new(None);

/// Sets the prosign rule that [`apply_bench_prosign_rule`] gives to every engine (`bench` only).
pub(crate) fn set_bench_prosign_rule(rule: Option<ProsignRule>) {
    if let Ok(mut g) = BENCH_PROSIGN_RULE.lock() {
        *g = rule;
    }
}

/// Gives `engine` the rule set by [`set_bench_prosign_rule`], if there is one. Without a rule
/// the engine is not touched at all (the default path is unchanged).
pub(crate) fn apply_bench_prosign_rule(engine: &mut Engine) {
    if let Ok(g) = BENCH_PROSIGN_RULE.lock() {
        give_rule(engine, *g);
    }
}

/// Gives `engine` the `rule` when there is one; with `None` the engine is left alone.
fn give_rule(engine: &mut Engine, rule: Option<ProsignRule>) {
    if rule.is_some() {
        engine.set_prosign_rule(rule);
    }
}

/// The copy guard `bench` gives to every engine it builds (set once by `bench`); `None` = off.
static BENCH_COPY_GUARD: Mutex<Option<CopyGuardConfig>> = Mutex::new(None);

/// Sets the copy guard that [`apply_bench_copy_guard`] gives to every engine (`bench` only).
pub(crate) fn set_bench_copy_guard(cfg: Option<CopyGuardConfig>) {
    if let Ok(mut g) = BENCH_COPY_GUARD.lock() {
        *g = cfg;
    }
}

/// Gives `engine` the copy guard set by [`set_bench_copy_guard`], if there is one; without it the
/// engine is not touched at all (the default path is unchanged).
pub(crate) fn apply_bench_copy_guard(engine: &mut Engine) {
    if let Ok(g) = BENCH_COPY_GUARD.lock() {
        if g.is_some() {
            engine.set_copy_guard(*g);
        }
    }
}

/// The optional copy guard of `Multi` mode (T26.3, SPEC §14 "Strażnik kopii"): of two channels
/// within 100 Hz that read similar text, the one with the lower confidence is silenced. Off by
/// default.
#[derive(Args, Clone, Copy, Debug, Default)]
pub struct CopyGuardArgs {
    /// Silence the channel with the lower confidence when two channels within 100 Hz read similar
    /// text (multi mode only). Off by default.
    #[arg(long)]
    pub copy_guard: bool,
    /// With `--copy-guard`: characters of the compared window (4 to 32; default 5,
    /// see SPEC §14).
    #[arg(long, value_name = "N", requires = "copy_guard")]
    pub(crate) copy_guard_chars: Option<usize>,
    /// With `--copy-guard`: smallest similarity (0.3 to 1; default 0.7) that makes two channels
    /// a pair.
    #[arg(long, value_name = "S", requires = "copy_guard")]
    pub(crate) copy_guard_sim: Option<f64>,
    /// With `--copy-guard`: the confidence of a channel is the mean over its last N characters
    /// (1 to 64); default 0 = over all of them.
    #[arg(long, value_name = "N", requires = "copy_guard")]
    pub(crate) copy_guard_conf_chars: Option<usize>,
}

impl CopyGuardArgs {
    /// The guard these flags ask for (`None` without `--copy-guard`).
    pub fn config(&self) -> Result<Option<CopyGuardConfig>> {
        if !self.copy_guard {
            return Ok(None);
        }
        let d = CopyGuardConfig::default();
        let cfg = CopyGuardConfig {
            window_chars: self.copy_guard_chars.unwrap_or(d.window_chars),
            min_sim: self.copy_guard_sim.unwrap_or(d.min_sim),
            conf_chars: self.copy_guard_conf_chars.unwrap_or(d.conf_chars),
        };
        if !(4..=32).contains(&cfg.window_chars) {
            bail!(
                "--copy-guard-chars must be from 4 to 32, got {}",
                cfg.window_chars
            );
        }
        if !(cfg.min_sim.is_finite() && (0.3..=1.0).contains(&cfg.min_sim)) {
            bail!(
                "--copy-guard-sim must be from 0.3 to 1, got {}",
                cfg.min_sim
            );
        }
        if cfg.conf_chars > 64 {
            bail!(
                "--copy-guard-conf-chars must be from 0 to 64, got {}",
                cfg.conf_chars
            );
        }
        Ok(Some(cfg))
    }

    /// Fails when the guard is asked for outside multi mode, where it does nothing.
    pub fn check_multi(&self, multi: bool) -> Result<()> {
        if self.copy_guard && !multi {
            bail!("--copy-guard needs --mode multi");
        }
        Ok(())
    }
}

/// The interference guard `bench` gives to every engine it builds (set once by `bench`); `None` =
/// off.
static BENCH_QRN_GUARD: Mutex<Option<QrnGuardConfig>> = Mutex::new(None);

/// Sets the interference guard that [`apply_bench_qrn_guard`] gives to every engine (`bench` only).
pub(crate) fn set_bench_qrn_guard(cfg: Option<QrnGuardConfig>) {
    if let Ok(mut g) = BENCH_QRN_GUARD.lock() {
        *g = cfg;
    }
}

/// Gives `engine` the interference guard set by [`set_bench_qrn_guard`], if there is one; without
/// it the engine is not touched at all (the default path is unchanged).
pub(crate) fn apply_bench_qrn_guard(engine: &mut Engine) {
    if let Ok(g) = BENCH_QRN_GUARD.lock() {
        if g.is_some() {
            engine.set_qrn_guard(*g);
        }
    }
}

/// Parses a rule such as `cross_rate<4.0&duty<0.2` (both conditions) or `n_high<98|frac_te>0.3`
/// (either): one or two `FEATURE<THRESHOLD` / `FEATURE>THRESHOLD`, the direction being the one
/// the feature fires in (`cross_rate`, `n_high`, `duty` below; `longest_high_dits`, `frac_te`
/// above).
pub(crate) fn parse_qrn_rule(s: &str) -> Result<(QrnCond, Option<QrnCond>, bool)> {
    let (parts, all) = match (s.contains('&'), s.contains('|')) {
        (true, true) => bail!("--qrn-guard-rule: use either & or |, not both"),
        (true, false) => (s.split('&').collect::<Vec<_>>(), true),
        (false, true) => (s.split('|').collect::<Vec<_>>(), false),
        (false, false) => (vec![s], true),
    };
    if parts.len() > 2 {
        bail!("--qrn-guard-rule: at most two conditions");
    }
    let one = |p: &str| -> Result<QrnCond> {
        let p = p.trim();
        let (name, thr, below) = if let Some((n, t)) = p.split_once('<') {
            (n, t, true)
        } else if let Some((n, t)) = p.split_once('>') {
            (n, t, false)
        } else {
            bail!("--qrn-guard-rule: `{p}` is not FEATURE<THRESHOLD or FEATURE>THRESHOLD");
        };
        let name = name.trim();
        let feature = QrnFeature::from_name(name).with_context(|| {
            let all: Vec<&str> = QrnFeature::ALL.iter().map(|f| f.name()).collect();
            format!(
                "--qrn-guard-rule: unknown feature `{name}` (one of {})",
                all.join(", ")
            )
        })?;
        if feature.flags_below() != below {
            bail!(
                "--qrn-guard-rule: {name} fires {} the threshold, write it with `{}`",
                if below { "above" } else { "below" },
                if below { ">" } else { "<" }
            );
        }
        let threshold: f64 = thr
            .trim()
            .parse()
            .with_context(|| format!("--qrn-guard-rule: `{thr}` is not a number"))?;
        if !threshold.is_finite() {
            bail!("--qrn-guard-rule: the threshold of {name} must be finite");
        }
        Ok(QrnCond { feature, threshold })
    };
    let first = one(parts[0])?;
    let second = parts.get(1).map(|p| one(p)).transpose()?;
    Ok((first, second, all))
}

/// The optional interference guard of `Multi` mode (T31.2, SPEC §14 "Strażnik zakłóceń"): a
/// channel whose envelope, after a horizon of up to 15 s, does not look like keying is silenced.
/// Off by default.
#[derive(Args, Clone, Debug, Default)]
pub struct QrnGuardArgs {
    /// Silence a channel whose envelope looks like interference rather than keying (multi mode
    /// only). Off by default.
    #[arg(long)]
    pub qrn_guard: bool,
    /// With `--qrn-guard`: seconds of envelope the decision uses (6 to 15; default in SPEC §14).
    #[arg(long, value_name = "S", requires = "qrn_guard")]
    pub(crate) qrn_guard_horizon: Option<f64>,
    /// With `--qrn-guard`: the rule, one or two conditions `FEATURE<T` / `FEATURE>T` joined by `&`
    /// (both) or `|` (either), e.g. `cross_rate<4.0&duty<0.2`. Features: cross_rate, n_high,
    /// duty (fire below), longest_high_dits, frac_te (fire above). Default in SPEC §14.
    #[arg(long, value_name = "RULE", requires = "qrn_guard")]
    pub(crate) qrn_guard_rule: Option<String>,
}

impl QrnGuardArgs {
    /// The guard these flags ask for (`None` without `--qrn-guard`).
    pub fn config(&self) -> Result<Option<QrnGuardConfig>> {
        if !self.qrn_guard {
            return Ok(None);
        }
        let mut cfg = QrnGuardConfig::default();
        if let Some(h) = self.qrn_guard_horizon {
            if !(h.is_finite() && (6.0..=15.0).contains(&h)) {
                bail!("--qrn-guard-horizon must be from 6 to 15, got {h}");
            }
            cfg.horizon_s = h;
        }
        if let Some(r) = &self.qrn_guard_rule {
            (cfg.first, cfg.second, cfg.all) = parse_qrn_rule(r)?;
        }
        Ok(Some(cfg))
    }

    /// Fails when the guard is asked for outside multi mode, where it does nothing.
    pub fn check_multi(&self, multi: bool) -> Result<()> {
        if self.qrn_guard && !multi {
            bail!("--qrn-guard needs --mode multi");
        }
        Ok(())
    }
}

/// The optional rule against invented prosigns and `<ERR>` of the neural decoder (T21.22).
#[derive(Args, Clone, Copy, Debug, Default)]
pub struct ProsignArgs {
    /// Emit a prosign (`<SK>`, `<KN>`, `<AS>`) or `<ERR>` only if its confidence is at least P
    /// (0..=1); below it the token is dropped. Off by default; neural decoder only.
    #[arg(long, value_name = "P")]
    pub(crate) prosign_min_conf: Option<f32>,
    /// With `--prosign-min-conf`: replace the token by the most probable non-prosign token of
    /// the same frames instead of dropping it.
    #[arg(long, requires = "prosign_min_conf")]
    pub(crate) prosign_alt: bool,
}

impl ProsignArgs {
    /// The rule these flags ask for (`None` without `--prosign-min-conf`).
    pub fn rule(&self) -> Result<Option<ProsignRule>> {
        let Some(p) = self.prosign_min_conf else {
            return Ok(None);
        };
        if !(p.is_finite() && (0.0..=1.0).contains(&p)) {
            bail!("--prosign-min-conf must be a number from 0 to 1, got {p}");
        }
        Ok(Some(ProsignRule {
            min_conf: p,
            fallback: if self.prosign_alt {
                ProsignFallback::Alternative
            } else {
                ProsignFallback::Drop
            },
        }))
    }

    /// Fails when a rule is asked for but the decoder is not the neural one.
    pub fn check_decoder(&self, neural: bool) -> Result<()> {
        if self.prosign_min_conf.is_some() && !neural {
            bail!("--prosign-min-conf needs --decoder neural");
        }
        Ok(())
    }
}

/// Engine mode of a command (`--mode`).
#[derive(Clone, Copy, ValueEnum)]
pub enum ModeArg {
    Fixed,
    Single,
    Multi,
}

/// Decoder of a command (`classic` or `neural`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum DecoderArg {
    Classic,
    Neural,
}

impl DecoderArg {
    /// Parses a decoder name given as plain text (`bench`, `gate`, `perf`).
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "classic" => Ok(DecoderArg::Classic),
            "neural" => Ok(DecoderArg::Neural),
            other => bail!("unknown decoder '{other}' (known: classic, neural)"),
        }
    }

    /// The name on the command line and in reports.
    pub fn as_str(self) -> &'static str {
        match self {
            DecoderArg::Classic => "classic",
            DecoderArg::Neural => "neural",
        }
    }

    /// The engine's decoder; `model` is used by `neural` only (the engine loads it).
    pub fn kind(self, model: &Path) -> DecoderKind {
        match self {
            DecoderArg::Classic => DecoderKind::Classic,
            DecoderArg::Neural => DecoderKind::Neural {
                model_dir: model.to_path_buf(),
            },
        }
    }
}

/// A decoder whose model (for `neural`) was loaded once, to fail early and to read its name.
pub struct ResolvedDecoder {
    /// The engine's decoder.
    pub kind: DecoderKind,
    /// The model's name from its `meta.json` (`neural` only).
    pub model_name: Option<String>,
}

impl ResolvedDecoder {
    /// `classic` or `neural:<model name>`, as written in bench and gate results.
    pub fn label(&self) -> String {
        match &self.model_name {
            Some(name) => format!("neural:{name}"),
            None => "classic".into(),
        }
    }
}

/// The decoder named `name` (`classic` or `neural`) with the model directory `model`, which
/// `neural` needs; the model is loaded here so a bad directory fails before any work.
pub fn resolve_decoder(name: &str, model: Option<&Path>) -> Result<ResolvedDecoder> {
    let arg = DecoderArg::parse(name)?;
    if arg == DecoderArg::Classic {
        return Ok(ResolvedDecoder {
            kind: DecoderKind::Classic,
            model_name: None,
        });
    }
    let dir = model.context("--decoder neural needs --model DIR")?;
    let loaded =
        cw_decode::Model::load(dir).with_context(|| format!("loading model {}", dir.display()))?;
    Ok(ResolvedDecoder {
        kind: arg.kind(dir),
        model_name: Some(loaded.meta().name.clone()),
    })
}

/// Largest `--lm-weight` (the range of the web page).
pub const MAX_LM_WEIGHT: f32 = 5.0;
/// Largest `--call-bonus` (the range of the web page).
pub const MAX_CALL_BONUS: f32 = 20.0;

/// Refuses an `--lm-weight` outside 0 to 5 or a `--call-bonus` outside 0 to 20 (NaN, negative or huge values used to switch
/// the context off without a word).
pub fn check_context_weights(lm_weight: f32, call_bonus: f32) -> Result<()> {
    if !(0.0..=MAX_LM_WEIGHT).contains(&lm_weight) {
        bail!("--lm-weight {lm_weight} is outside 0 to {MAX_LM_WEIGHT}");
    }
    if !(0.0..=MAX_CALL_BONUS).contains(&call_bonus) {
        bail!("--call-bonus {call_bonus} is outside 0 to {MAX_CALL_BONUS}");
    }
    Ok(())
}

/// The options of the context (T8.5, M10, T10.4): `bench`, `decode`, `listen` and `iq decode`
/// share them.
#[derive(Args, Clone, Debug)]
pub struct ContextArgs {
    /// Revise finished transmissions with context (for `decode` and `listen`: needs `--decoder
    /// neural`; always neural in `iq decode`), and `--lm`: the text printed is the revised one; with
    /// `--json` both versions are given.
    #[arg(long)]
    pub context: bool,
    /// n-gram language model file, for `--context`.
    #[arg(long)]
    pub lm: Option<PathBuf>,
    /// Callsign book (`MASTER.SCP`), for `--context`.
    #[arg(long)]
    pub scp: Option<PathBuf>,
    /// Callsigns of ordinary traffic with their weights (`databases/active-calls.txt`, T67.68), for `--context` with `--scp`. Used with
    /// the general profile only. Off by default; the programs have it on.
    #[arg(long, value_name = "FILE")]
    pub active_calls: Option<PathBuf>,
    /// Country file (`cty.dat`, e.g. `databases/cty.dat`) for the zone check of the contest
    /// profile with a CQ zone (T10.4): zones that do not fit the sender's country are reported.
    #[arg(long)]
    pub cty: Option<PathBuf>,
    /// Context profile for `--context`: general (default), contest or dx.
    #[arg(long, default_value = "general")]
    pub profile: String,
    /// Contest exchange after the report: zone, serial, any or list:FILE (with `--profile contest`).
    #[arg(long)]
    pub exchange: Option<String>,
    /// Contest from the catalogue (`cw-cli contests`), with `--profile contest`; excludes `--exchange`.
    #[arg(long)]
    pub contest: Option<String>,
    /// Contest catalogue file.
    #[arg(long, default_value = crate::cmd_contests::DEFAULT_CATALOGUE)]
    pub(crate) contests_file: PathBuf,
    /// The expedition's callsign (with `--profile dx`).
    #[arg(long)]
    pub(crate) dx_call: Option<String>,
    /// Weight of the language model.
    #[arg(long, default_value_t = 0.1, allow_negative_numbers = true)]
    pub lm_weight: f32,
    /// Bonus for a known callsign.
    #[arg(long, default_value_t = 4.0, allow_negative_numbers = true)]
    pub call_bonus: f32,
    /// Log-score per token added to the revision search (0 to 3; 0 = off, the default).
    #[arg(long, default_value_t = 0.0)]
    pub(crate) length_bonus: f32,
    /// Beam width of the revision search (1 to 256).
    #[arg(long, default_value_t = cw_engine::DEFAULT_BEAM)]
    pub beam: usize,
    /// Hypotheses kept by the revision search (1 to the beam).
    #[arg(long, default_value_t = cw_engine::DEFAULT_N_BEST)]
    pub(crate) n_best: usize,
    /// Language model of the profile's traffic, for `--context` (T38.4, stage 3): with `--lm
    /// models/lm-v1.json` the file next to it is read, `lm-contest-v1.json` for `--profile
    /// contest`, `lm-dx-v1.json` for `dx`, `lm-ragchew-v1.json` for `general`. Off by default.
    #[arg(long)]
    pub(crate) lm_mode: bool,
    /// Memory of the channel, for `--context` (T38.4, stage 4): the callsign-shaped words of the
    /// finished transmissions of a channel give a bonus to the later revisions on it, for 10 minutes
    /// of stream time, 64 words at most. Off by default.
    #[arg(long)]
    pub memory: bool,
    /// Revise while a long transmission goes on (M48, T48.4), for `--context` with the general
    /// profile: the decoder cuts the transmission into segments of about 8 s that are searched one by
    /// one, so a revision comes at most about 12 s behind the stream. The text printed is built as
    /// before; `decode` also prints the number of revisions dropped as late (`rolling late: N`) to
    /// stderr, and the event log of `--events-out` gets the `Settled` events. With another profile
    /// the flag is ignored (a warning on stderr). Off by default.
    #[arg(long)]
    pub rolling: bool,
    /// Second opinion (T67.7), for `--context`: every transmission of which the network is not sure is read once more from its
    /// sound by another decoder, whose character model this file is (`models/lm-v1.json`, also with another `--lm`); the
    /// callsigns are those of `--scp`. With `--rolling` it knows conversations as well (from `--lm` and `--words`), and it reads
    /// also what a hand keyed and the network is sure of. Off by default; the programs have it on.
    #[arg(long, value_name = "FILE")]
    pub second_lm: Option<PathBuf>,
    /// With `--rolling --second-lm`: a segment is read again when two seconds of the sound after it have come, not as soon as it is over (T74.1b; SPEC §35,
    /// "Dźwięk za granicą"). For the general profile. Off by default, as in the programs.
    #[arg(long)]
    pub later_sound: bool,
    /// Conversations that are not in English, for `--second-lm` with `--rolling` (T74.5): their language model
    /// (`models/lm-ragchew-foreign-v2.json`). The second opinion takes it in place of `--lm` once the words of the station have told that it speaks
    /// another language. Without `--rolling` it is not used.
    #[arg(long, value_name = "FILE")]
    pub second_foreign: Option<PathBuf>,
    /// Word list and rewards of the word scorer (T48.7).
    #[command(flatten)]
    pub words: WordsArgs,
}

/// The file of `--active-calls`, checked: the engine leaves out a list that it cannot read, a measurement has to stop.
pub(crate) fn active_calls(file: Option<&Path>, has_book: bool) -> Result<Option<PathBuf>> {
    let Some(file) = file else {
        return Ok(None);
    };
    if !has_book {
        bail!("--active-calls needs --scp");
    }
    cw_lang::ActiveCalls::load(file).with_context(|| format!("reading {}", file.display()))?;
    Ok(Some(file.to_path_buf()))
}

/// The options of the word scorer (T48.7, M48): a list of words and the reward for a finished
/// word that is on it. `bench`, `decode`, `listen` and `perf` share them (through [`ContextArgs`]
/// and `BenchArgs`); `cw-lab iq` refuses them. Off by default: with no list and both rewards 0 the
/// context is the one of before.
#[derive(Args, Clone, Debug, Default)]
pub struct WordsArgs {
    /// List of English words, one per line (`databases/scowl-60.txt`), for the word scorer; with
    /// `--context`, the general profile, and `--word-bonus` or `--word-letter-bonus`. One-letter
    /// words are not taken from this list (see `--abbrev`).
    #[arg(long)]
    pub words: Option<PathBuf>,
    /// List of CW abbreviations, one per line (`databases/cw-abbrev.txt`), the second list of the
    /// word scorer; the one-letter words (`A`, `I`, `U`) come from here only.
    #[arg(long)]
    pub abbrev: Option<PathBuf>,
    /// Fixed reward for a finished word of the lists (0 to 10; 0 = off, the default). The reward
    /// of a word is this plus `--word-letter-bonus` times its length.
    #[arg(long, default_value_t = 0.0)]
    pub word_bonus: f32,
    /// Reward per character of a finished word of the lists (0 to 3; 0 = off, the default).
    #[arg(long, default_value_t = 0.0)]
    pub word_letter_bonus: f32,
}

impl WordsArgs {
    /// Whether any of the flags is set.
    pub fn is_set(&self) -> bool {
        self.words.is_some()
            || self.abbrev.is_some()
            || self.word_bonus != 0.0
            || self.word_letter_bonus != 0.0
    }

    /// Checks the flags of a run that has a context: the ranges, a reward needs a list, and a
    /// list needs a reward. The same check for every command.
    pub fn check(&self) -> Result<()> {
        cw_engine::check_words(
            self.word_bonus,
            self.word_letter_bonus,
            self.words.is_some() || self.abbrev.is_some(),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        if (self.words.is_some() || self.abbrev.is_some())
            && self.word_bonus == 0.0
            && self.word_letter_bonus == 0.0
        {
            bail!("--words and --abbrev need --word-bonus or --word-letter-bonus");
        }
        Ok(())
    }

    /// Refuses the flags where there is no context.
    pub fn need_context(&self) -> Result<()> {
        if self.is_set() {
            bail!("--words, --abbrev, --word-bonus and --word-letter-bonus need --context");
        }
        Ok(())
    }

    /// Puts the flags into `cfg`. The word scorer acts in the general profile only: with another
    /// profile the flags are ignored, with a warning on stderr (as `--rolling`), and `cfg` stays
    /// as it was. Returns whether the flags were put.
    pub fn apply(&self, cfg: &mut ContextConfig) -> bool {
        if !self.is_set() {
            return false;
        }
        if !matches!(cfg.profile, ContextProfile::General) {
            eprintln!("warning: the word scorer acts in the general profile only; ignored");
            return false;
        }
        cfg.words_path = self.words.clone();
        cfg.abbrev_path = self.abbrev.clone();
        cfg.word_bonus = self.word_bonus;
        cfg.word_letter_bonus = self.word_letter_bonus;
        true
    }
}

/// Adds the word scorer to the JSON of a run, only when the context has one (so the output of a
/// run without the flags is the output of before).
pub fn words_json(cfg: Option<&ContextConfig>, o: &mut serde_json::Map<String, serde_json::Value>) {
    let list = cfg.filter(|c| cw_engine::active_calls_apply(&c.profile));
    if let Some(p) = list.and_then(|c| c.active_path.as_ref()) {
        o.insert("active_calls".to_string(), p.display().to_string().into());
    }
    if let Some(c) = cfg.filter(|c| c.words_wanted()) {
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string());
        o.insert(
            "words".to_string(),
            serde_json::json!({
                "words": path(&c.words_path), "abbrev": path(&c.abbrev_path),
                "word_bonus": c.word_bonus, "word_letter_bonus": c.word_letter_bonus,
            }),
        );
    }
}

/// Whether `--rolling` acts with this profile (the general one only); with another profile it
/// warns on stderr and says no, so the run is the run without the flag.
pub fn rolling_applies(profile: &ContextProfile) -> bool {
    if matches!(profile, ContextProfile::General) {
        true
    } else {
        eprintln!("warning: --rolling acts in the general profile only; ignored");
        false
    }
}

/// The second opinion of `--second-lm`: every transmission that needs one is read again, however long it takes; with `--rolling` it
/// knows conversations as well, as in the programs. A transmission is read in parts, as in the programs.
/// `foreign` = the file of `--second-foreign`, `later_sound` = [`SecondOpinion::later_sound`].
pub(crate) fn second_opinion(
    lm: Option<&Path>,
    rolling: bool,
    foreign: Option<&Path>,
    later_sound: bool,
) -> Option<SecondOpinion> {
    lm.map(|p| SecondOpinion {
        lm_path: p.to_path_buf(),
        at_once: 0,
        talk: rolling,
        in_parts: true,
        later_sound,
        one_station: true,
        foreign: foreign.map(Path::to_path_buf),
    })
}

impl ContextArgs {
    /// Refuses `--rolling` where the context is not the engine's (the `iq` commands of `cw-lab`
    /// keep the measurements of the band on the behaviour of before M48).
    pub fn refuse_rolling(&self, command: &str) -> Result<()> {
        if self.rolling {
            bail!("--rolling does not apply to {command}");
        }
        Ok(())
    }

    /// Refuses the word scorer flags where the context is not the engine's (the `iq` commands of
    /// `cw-lab`, as for `--rolling`: the measurements of the band stay as before).
    pub fn refuse_words(&self, command: &str) -> Result<()> {
        if self.words.is_set() {
            bail!("--words, --abbrev and the word bonuses do not apply to {command}");
        }
        Ok(())
    }

    /// [`ContextArgs::config`] for the tracks of a band (the `iq` commands of `cw-lab`): the second opinion reads whole transmissions, as the
    /// programs do there. With `parts` it reads them in parts, as the live programs do; an error without `--second-lm`.
    pub fn config_of_tracks(&self, parts: bool) -> Result<Option<ContextConfig>> {
        let mut config = self.config()?;
        match config.as_mut().and_then(|c| c.second.as_mut()) {
            Some(second) => (second.in_parts, second.one_station) = (parts, false),
            None if parts => bail!("--second-parts needs --second-lm"),
            None => {}
        }
        Ok(config)
    }

    /// The context these flags ask for (`None` without `--context`). Without `--context` the
    /// flags that need it are refused.
    pub fn config(&self) -> Result<Option<ContextConfig>> {
        if !self.context {
            if !self.profile.eq_ignore_ascii_case("general")
                || self.exchange.is_some()
                || self.dx_call.is_some()
                || self.contest.is_some()
            {
                bail!("--profile, --exchange and --dx-call need --context");
            }
            if self.length_bonus != 0.0
                || self.beam != cw_engine::DEFAULT_BEAM
                || self.n_best != cw_engine::DEFAULT_N_BEST
            {
                bail!("--length-bonus, --beam and --n-best need --context");
            }
            if self.lm_mode {
                bail!("--lm-mode needs --context");
            }
            if self.memory {
                bail!("--memory needs --context");
            }
            if self.rolling {
                bail!("--rolling needs --context");
            }
            if self.second_lm.is_some() {
                bail!("--second-lm needs --context");
            }
            if self.active_calls.is_some() {
                bail!("--active-calls needs --context");
            }
            if self.second_foreign.is_some() {
                bail!("--second-foreign needs --second-lm");
            }
            if self.later_sound {
                bail!("--later-sound needs --context");
            }
            self.words.need_context()?;
            return Ok(None);
        }
        if self.later_sound && !(self.rolling && self.second_lm.is_some()) {
            bail!("--later-sound needs --rolling and --second-lm");
        }
        check_context_weights(self.lm_weight, self.call_bonus)?;
        let lm_path = self.lm.clone().context("--context needs --lm FILE")?;
        let profile = match &self.contest {
            Some(id) => {
                if self.exchange.is_some() || !self.profile.eq_ignore_ascii_case("contest") {
                    bail!("--contest needs --profile contest and excludes --exchange");
                }
                let cat = crate::cmd_contests::load(&self.contests_file, None)?;
                cat.get(id)
                    .with_context(|| format!("no contest '{id}' (see `cw-cli contests`)"))?
                    .profile()
            }
            None => ContextProfile::from_options(
                &self.profile,
                self.exchange.as_deref(),
                self.dx_call.as_deref(),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?,
        };
        let rolling = self.rolling && rolling_applies(&profile);
        if self.second_foreign.is_some() && self.second_lm.is_none() {
            bail!("--second-foreign needs --second-lm");
        }
        self.words.check()?;
        let mut cfg = ContextConfig {
            cty_path: self.cty.clone(),
            lm_path,
            scp_path: self.scp.clone(),
            active_path: active_calls(self.active_calls.as_deref(), self.scp.is_some())?,
            lm_weight: self.lm_weight,
            call_bonus: self.call_bonus,
            profile,
            length_bonus: self.length_bonus,
            beam: self.beam,
            n_best: self.n_best,
            lm_mode: self.lm_mode,
            memory: self.memory,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: second_opinion(
                self.second_lm.as_deref(),
                rolling,
                self.second_foreign.as_deref(),
                self.later_sound,
            ),
        };
        self.words.apply(&mut cfg);
        cfg.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Some(cfg))
    }
}

/// The options that decide how the engine is built.
#[derive(Args)]
pub struct EngineArgs {
    /// Channel mode.
    #[arg(long, value_enum, default_value = "single")]
    pub mode: ModeArg,
    /// Frequency (fixed) or target (single) in Hz.
    #[arg(long, default_value_t = 600.0)]
    pub freq: f64,
    /// Capture range for single mode in Hz.
    #[arg(long, default_value_t = 100.0)]
    pub capture: f64,
    /// Maximum channels for multi mode.
    #[arg(long, default_value_t = 8)]
    pub max_channels: usize,
    /// Decoder.
    #[arg(long, value_enum, default_value = "classic")]
    pub decoder: DecoderArg,
    /// Model directory for `--decoder neural`.
    #[arg(long, default_value = "models/cw-v1-s-v7")]
    pub model: PathBuf,
    /// Language model, callsign book, profile and weights of `--context`.
    #[command(flatten)]
    pub ctx: ContextArgs,
    /// Disable automatic frequency control.
    #[arg(long)]
    pub no_afc: bool,
    /// Rule against invented prosigns and `<ERR>` (T21.22), off by default.
    #[command(flatten)]
    pub prosign: ProsignArgs,
    /// Copy guard of multi mode (T26.3), off by default.
    #[command(flatten)]
    pub guard: CopyGuardArgs,
    /// Interference guard of multi mode (T31.2), off by default.
    #[command(flatten)]
    pub qrn: QrnGuardArgs,
}

impl EngineArgs {
    /// Name of the channel mode, as written in the event log header.
    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            ModeArg::Fixed => "fixed",
            ModeArg::Single => "single",
            ModeArg::Multi => "multi",
        }
    }

    /// Name of the decoder, as written in the event log header.
    pub fn decoder_name(&self) -> &'static str {
        self.decoder.as_str()
    }

    /// Refuses a frequency, capture range or channel count that no decoder can use (it used to give an empty text and exit
    /// code 0). The ranges are those of the web page: frequency 100 Hz to 45 % of the sample rate, capture 10 to 500 Hz,
    /// 1 to 32 channels.
    pub fn check_tuning(&self, rate: u32) -> Result<()> {
        let top = (f64::from(rate) * 0.45).min(3900.0);
        let in_range = |name: &str, v: f64, lo: f64, hi: f64, unit: &str| -> Result<()> {
            if v.is_finite() && (lo..=hi).contains(&v) {
                Ok(())
            } else {
                bail!("{name} {v} is outside {lo} to {hi} {unit}")
            }
        };
        match self.mode {
            ModeArg::Fixed => in_range("--freq", self.freq, 100.0, top, "Hz")?,
            ModeArg::Single => {
                in_range("--freq", self.freq, 100.0, top, "Hz")?;
                in_range("--capture", self.capture, 10.0, 500.0, "Hz")?;
            }
            ModeArg::Multi => in_range("--max-channels", self.max_channels as f64, 1.0, 32.0, "")?,
        }
        Ok(())
    }

    /// The engine configuration for audio at `rate` Hz.
    pub fn engine_config(&self, rate: u32) -> Result<EngineConfig> {
        let mode = match self.mode {
            ModeArg::Fixed => Mode::Fixed { freq_hz: self.freq },
            ModeArg::Single => Mode::Single {
                target_hz: self.freq,
                capture_hz: self.capture,
            },
            ModeArg::Multi => Mode::Multi {
                max_channels: self.max_channels,
            },
        };
        self.check_tuning(rate)?;
        let decoder = self.decoder.kind(&self.model);
        if self.ctx.context && !matches!(self.decoder, DecoderArg::Neural) {
            bail!("--context needs --decoder neural");
        }
        let context = self.ctx.config()?;
        Ok(EngineConfig {
            rtty: None,
            sample_rate: rate,
            mode,
            decoder,
            afc: !self.no_afc,
            emit_spectrum: false,
            capture_features: false,
            context,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ctx_args() -> ContextArgs {
        ContextArgs {
            context: false,
            lm: None,
            scp: None,
            active_calls: None,
            cty: None,
            profile: "general".into(),
            exchange: None,
            contest: None,
            contests_file: PathBuf::from(crate::cmd_contests::DEFAULT_CATALOGUE),
            dx_call: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            second_lm: None,
            later_sound: false,
            second_foreign: None,
            words: WordsArgs::default(),
        }
    }

    #[test]
    fn one_station_is_read_in_parts_and_the_tracks_of_a_band_are_not() {
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        // nothing to say without a second opinion
        assert!(a.config_of_tracks(false).unwrap().unwrap().second.is_none());
        assert_eq!(
            a.config_of_tracks(true).unwrap_err().to_string(),
            "--second-parts needs --second-lm"
        );
        a.second_lm = Some(PathBuf::from("models/lm-v1.json"));
        let parts = |c: Option<ContextConfig>| c.unwrap().second.unwrap().in_parts;
        for rolling in [false, true] {
            a.rolling = rolling;
            assert!(parts(a.config().unwrap()));
            assert!(!parts(a.config_of_tracks(false).unwrap()));
            assert!(parts(a.config_of_tracks(true).unwrap()));
            // where another station is close the first reading stays, but only for one station
            let one = |c: Option<ContextConfig>| c.unwrap().second.unwrap().one_station;
            assert!(one(a.config().unwrap()));
            assert!(!one(a.config_of_tracks(false).unwrap()));
            assert!(!one(a.config_of_tracks(true).unwrap()));
        }
    }

    #[test]
    fn a_conversation_hears_what_comes_after_a_segment_only_when_told_to() {
        let mut a = ctx_args();
        a.later_sound = true;
        assert!(a.config().is_err());
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        let missing = "--later-sound needs --rolling and --second-lm";
        assert_eq!(a.config().unwrap_err().to_string(), missing);
        a.second_lm = Some(PathBuf::from("models/lm-v1.json"));
        assert_eq!(a.config().unwrap_err().to_string(), missing);
        a.rolling = true;
        let later = |a: &ContextArgs| a.config().unwrap().unwrap().second.unwrap().later_sound;
        assert!(later(&a));
        a.later_sound = false;
        assert!(!later(&a));
    }

    #[test]
    fn the_second_opinion_is_off_by_default_and_needs_context() {
        let mut a = ctx_args();
        a.second_lm = Some(PathBuf::from("models/lm-v1.json"));
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--second-lm needs --context"
        );
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        let second = a.config().unwrap().unwrap().second.unwrap();
        assert_eq!(
            (Some(second.lm_path), second.at_once),
            (a.second_lm.clone(), 0)
        );
        a.second_foreign = Some(PathBuf::from("foreign.json"));
        let second = a.config().unwrap().unwrap().second.unwrap();
        assert_eq!(second.foreign, a.second_foreign);
        a.second_lm = None;
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--second-foreign needs --second-lm"
        );
        a.second_foreign = None;
        assert_eq!(a.config().unwrap().unwrap().second, None);
    }

    #[test]
    fn the_search_flags_need_context_and_are_range_checked() {
        let mut a = ctx_args();
        a.beam = 64;
        let e = a.config().unwrap_err().to_string();
        assert_eq!(e, "--length-bonus, --beam and --n-best need --context");
        // with context, a width outside its range is refused before any engine is built
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        a.beam = 8;
        a.n_best = 9;
        let e = a.config().unwrap_err().to_string();
        assert!(e.contains("n-best 9 is outside 1 to the beam (8)"), "{e}");
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        a.length_bonus = 1.5;
        let c = a.config().unwrap().unwrap();
        assert_eq!((c.length_bonus, c.beam, c.n_best), (1.5, 16, 3));
    }

    #[test]
    fn memory_is_off_by_default_and_needs_context() {
        let mut a = ctx_args();
        a.memory = true;
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--memory needs --context"
        );
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        assert!(!a.config().unwrap().unwrap().memory);
        a.memory = true;
        assert!(a.config().unwrap().unwrap().memory);
    }

    #[test]
    fn rolling_is_off_by_default_needs_context_and_acts_in_the_general_profile_only() {
        let mut a = ctx_args();
        a.rolling = true;
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--rolling needs --context"
        );
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        assert!(!a.config().unwrap().unwrap().rolling);
        a.rolling = true;
        assert!(a.config().unwrap().unwrap().rolling);
        assert!(a.refuse_rolling("iq decode").is_err());
        // another profile: the flag is ignored (with a warning), the context is the one without it
        a.profile = "contest".into();
        a.exchange = Some("zone".into());
        assert!(!a.config().unwrap().unwrap().rolling);
        a.rolling = false;
        assert!(a.refuse_rolling("iq decode").is_ok());
    }

    fn words_args(words: bool, bonus: f32, letter: f32) -> WordsArgs {
        WordsArgs {
            words: words.then(|| PathBuf::from("databases/scowl-60.txt")),
            abbrev: None,
            word_bonus: bonus,
            word_letter_bonus: letter,
        }
    }

    #[test]
    fn the_word_scorer_is_off_by_default_and_needs_context_a_list_and_a_reward() {
        // no flags: no words in the context
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        let c = a.config().unwrap().unwrap();
        assert!(!c.words_wanted() && c.words_path.is_none() && c.abbrev_path.is_none());
        assert_eq!((c.word_bonus, c.word_letter_bonus), (0.0, 0.0));
        // without --context the flags are refused
        let mut b = ctx_args();
        b.words = words_args(true, 1.0, 0.3);
        assert_eq!(
            b.config().unwrap_err().to_string(),
            "--words, --abbrev, --word-bonus and --word-letter-bonus need --context"
        );
        // a reward without a list, a list without a reward, a reward outside its range
        a.words = words_args(false, 1.0, 0.0);
        let e = a.config().unwrap_err().to_string();
        assert!(e.contains("a word bonus needs a word list"), "{e}");
        a.words = words_args(true, 0.0, 0.0);
        let e = a.config().unwrap_err().to_string();
        assert!(
            e.contains("need --word-bonus or --word-letter-bonus"),
            "{e}"
        );
        a.words = words_args(true, 11.0, 0.0);
        let e = a.config().unwrap_err().to_string();
        assert!(e.contains("word bonus 11 is outside 0 to 10"), "{e}");
        a.words = words_args(true, 1.0, 3.5);
        let e = a.config().unwrap_err().to_string();
        assert!(e.contains("word letter bonus 3.5 is outside 0 to 3"), "{e}");
        // a good setting reaches the configuration
        a.words = words_args(true, 1.0, 0.3);
        let c = a.config().unwrap().unwrap();
        assert!(c.words_wanted());
        assert_eq!((c.word_bonus, c.word_letter_bonus), (1.0, 0.3));
        assert_eq!(c.words_path, Some(PathBuf::from("databases/scowl-60.txt")));
        // another profile: ignored (with a warning), the configuration as without the flags
        a.profile = "contest".into();
        a.exchange = Some("zone".into());
        let c = a.config().unwrap().unwrap();
        assert!(!c.words_wanted() && c.words_path.is_none());
        assert_eq!((c.word_bonus, c.word_letter_bonus), (0.0, 0.0));
        // the iq commands of cw-lab refuse the flags
        assert!(a.refuse_words("iq decode").is_err());
        a.words = WordsArgs::default();
        assert!(a.refuse_words("iq decode").is_ok());
    }

    #[test]
    fn the_word_flags_json_is_written_only_when_the_scorer_is_on() {
        let mut o = serde_json::Map::new();
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        words_json(a.config().unwrap().as_ref(), &mut o);
        words_json(None, &mut o);
        assert!(o.is_empty());
        a.words = words_args(true, 1.0, 0.3);
        words_json(a.config().unwrap().as_ref(), &mut o);
        let w = &o["words"];
        assert_eq!(w["words"], "databases/scowl-60.txt");
        assert!(w["abbrev"].is_null());
        assert_eq!(w["word_bonus"], 1.0);
    }

    #[test]
    fn a_list_of_callsigns_needs_a_book_and_has_to_be_one() {
        let dir = cw_testkit::temp_dir().join(format!("cw-active-arg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good.txt"), dir.join("bad.txt"));
        std::fs::write(&good, "* 2\nK1ABC 3\n").unwrap();
        std::fs::write(&bad, "K1ABC\n").unwrap();
        let mut a = ctx_args();
        a.active_calls = Some(good.clone());
        assert!(a.config().is_err());
        (a.context, a.lm) = (true, Some(PathBuf::from("lm.json")));
        assert!(a.config().is_err());
        a.scp = Some(PathBuf::from("MASTER.SCP"));
        let cfg = a.config().unwrap().unwrap();
        assert_eq!(cfg.active_path, Some(good.clone()));
        let mut o = serde_json::Map::new();
        words_json(Some(&cfg), &mut o);
        assert_eq!(o["active_calls"], good.display().to_string());
        // in a contest the list is not used, and the report does not name it
        a.profile = "contest".into();
        o.clear();
        words_json(a.config().unwrap().as_ref(), &mut o);
        assert!(o.is_empty());
        a.active_calls = Some(bad);
        let e = a.config().unwrap_err().to_string();
        std::fs::remove_dir_all(&dir).ok();
        assert!(e.contains("bad.txt"), "{e}");
    }

    #[test]
    fn lm_mode_is_off_by_default_and_needs_context() {
        let mut a = ctx_args();
        a.lm_mode = true;
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--lm-mode needs --context"
        );
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        assert!(!a.config().unwrap().unwrap().lm_mode);
        a.lm_mode = true;
        a.profile = "contest".into();
        a.exchange = Some("zone".into());
        let c = a.config().unwrap().unwrap();
        assert!(c.lm_mode);
        assert_eq!(
            cw_engine::effective_lm_path(&c),
            PathBuf::from("models/lm-contest-v1.json")
        );
    }

    #[test]
    fn context_is_off_by_default_and_its_flags_need_it() {
        assert!(ctx_args().config().unwrap().is_none());
        let mut a = ctx_args();
        a.profile = "DX".into();
        let e = a.config().unwrap_err().to_string();
        assert_eq!(e, "--profile, --exchange and --dx-call need --context");
        let mut a = ctx_args();
        a.dx_call = Some("3Y0X".into());
        assert!(a.config().is_err());
    }

    #[test]
    fn context_needs_a_language_model_and_the_contest_rules() {
        let mut a = ctx_args();
        a.context = true;
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--context needs --lm FILE"
        );
        a.lm = Some(PathBuf::from("models/lm-v1.json"));
        let c = a.config().unwrap().unwrap();
        assert_eq!(c.profile, ContextProfile::General);
        assert_eq!(c.lm_path, PathBuf::from("models/lm-v1.json"));
        a.contest = Some("cqww".into());
        a.exchange = Some("zone".into());
        assert_eq!(
            a.config().unwrap_err().to_string(),
            "--contest needs --profile contest and excludes --exchange"
        );
    }

    #[test]
    fn engine_config_refuses_context_without_the_neural_decoder() {
        let mut a = parsed_engine_args(&["--context", "--lm", "models/lm-v1.json"]);
        a.decoder = DecoderArg::Classic;
        let e = a.engine_config(8000).unwrap_err().to_string();
        assert_eq!(e, "--context needs --decoder neural");
    }

    #[test]
    fn nonsense_weights_and_tuning_are_refused() {
        for (w, b) in [
            (f32::NAN, 4.0),
            (1e30, 4.0),
            (-1.0, 4.0),
            (0.1, f32::NAN),
            (0.1, -1.0),
            (0.1, 21.0),
        ] {
            assert!(check_context_weights(w, b).is_err(), "{w} {b}");
        }
        assert!(check_context_weights(0.0, 0.0).is_ok());
        assert!(check_context_weights(5.0, 20.0).is_ok());
        let mut a = ctx_args();
        a.context = true;
        a.lm = Some(PathBuf::from("lm.json"));
        a.lm_weight = f32::NAN;
        assert!(a.config().unwrap_err().to_string().contains("--lm-weight"));
        for bad in ["0", "NaN", "inf", "1e9", "5000"] {
            let a = parsed_engine_args(&["--mode", "fixed", "--freq", bad]);
            let e = a.check_tuning(8000).unwrap_err().to_string();
            assert!(e.contains("--freq"), "{bad}: {e}");
        }
        assert!(parsed_engine_args(&["--capture", "0"])
            .check_tuning(8000)
            .is_err());
        assert!(
            parsed_engine_args(&["--mode", "multi", "--max-channels", "0"])
                .check_tuning(8000)
                .is_err()
        );
        assert!(
            parsed_engine_args(&["--mode", "multi", "--max-channels", "33"])
                .check_tuning(8000)
                .is_err()
        );
        assert!(parsed_engine_args(&["--freq", "650"])
            .check_tuning(8000)
            .is_ok());
        // a frequency above the sample-rate limit is refused only at that rate
        assert!(parsed_engine_args(&["--freq", "3700"])
            .check_tuning(8000)
            .is_err());
        assert!(parsed_engine_args(&["--freq", "3700"])
            .check_tuning(16000)
            .is_ok());
    }

    /// The engine options of a command line (`--mode` and `--decoder` are in the defaults).
    fn parsed_engine_args(extra: &[&str]) -> EngineArgs {
        use clap::Parser;
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            eng: EngineArgs,
        }
        let mut argv = vec!["test", "--decoder", "neural"];
        argv.extend_from_slice(extra);
        Wrap::parse_from(argv).eng
    }

    fn model_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7")
    }

    #[test]
    fn decoder_names_round_trip() {
        for d in [DecoderArg::Classic, DecoderArg::Neural] {
            assert_eq!(DecoderArg::parse(d.as_str()).unwrap(), d);
        }
        let e = DecoderArg::parse("gpt").unwrap_err().to_string();
        assert!(e.contains("unknown decoder 'gpt'"), "{e}");
        assert!(DecoderArg::parse("Neural").is_err());
    }

    #[test]
    fn kind_uses_the_model_for_neural_only() {
        let m = Path::new("some/model");
        assert!(matches!(DecoderArg::Classic.kind(m), DecoderKind::Classic));
        match DecoderArg::Neural.kind(m) {
            DecoderKind::Neural { model_dir } => assert_eq!(model_dir, m),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn resolve_classic_needs_no_model() {
        let r = resolve_decoder("classic", None).unwrap();
        assert!(matches!(r.kind, DecoderKind::Classic));
        assert_eq!(r.model_name, None);
        assert_eq!(r.label(), "classic");
    }

    #[test]
    fn resolve_neural_loads_the_model_and_names_it() {
        let dir = model_dir();
        let r = resolve_decoder("neural", Some(&dir)).unwrap();
        assert_eq!(r.model_name.as_deref(), Some("cw-v1-s-v7"));
        assert_eq!(r.label(), "neural:cw-v1-s-v7");
        assert!(matches!(r.kind, DecoderKind::Neural { .. }));
    }

    #[test]
    fn prosign_args_are_off_by_default_and_validated() {
        let none = ProsignArgs::default();
        assert_eq!(none.rule().unwrap(), None);
        assert!(none.check_decoder(false).is_ok());
        let a = ProsignArgs {
            prosign_min_conf: Some(0.9),
            prosign_alt: false,
        };
        assert_eq!(
            a.rule().unwrap(),
            Some(ProsignRule {
                min_conf: 0.9,
                fallback: ProsignFallback::Drop
            })
        );
        let b = ProsignArgs {
            prosign_alt: true,
            ..a
        };
        assert_eq!(
            b.rule().unwrap().map(|r| r.fallback),
            Some(ProsignFallback::Alternative)
        );
        for bad in [-0.1f32, 1.5, f32::NAN, f32::INFINITY] {
            let c = ProsignArgs {
                prosign_min_conf: Some(bad),
                prosign_alt: false,
            };
            assert!(c.rule().is_err(), "{bad}");
        }
        assert!(a.check_decoder(false).is_err());
        assert!(a.check_decoder(true).is_ok());
    }

    #[test]
    fn qrn_guard_args_are_off_by_default_and_validated() {
        let none = QrnGuardArgs::default();
        assert_eq!(none.config().unwrap(), None);
        assert!(none.check_multi(false).is_ok());
        let on = QrnGuardArgs {
            qrn_guard: true,
            ..QrnGuardArgs::default()
        };
        assert_eq!(on.config().unwrap(), Some(QrnGuardConfig::default()));
        assert!(on.check_multi(false).is_err() && on.check_multi(true).is_ok());
        let tuned = QrnGuardArgs {
            qrn_guard: true,
            qrn_guard_horizon: Some(12.0),
            qrn_guard_rule: Some("cross_rate<4.5 & longest_high_dits>9".into()),
        };
        let c = tuned.config().unwrap().unwrap();
        assert_eq!(c.horizon_s, 12.0);
        assert_eq!(c.first.feature, QrnFeature::CrossRate);
        assert_eq!(c.first.threshold, 4.5);
        assert_eq!(
            c.second.map(|x| x.feature),
            Some(QrnFeature::LongestHighDits)
        );
        assert!(c.all);
        for h in [5.9, 15.1, f64::NAN] {
            let bad = QrnGuardArgs {
                qrn_guard: true,
                qrn_guard_horizon: Some(h),
                qrn_guard_rule: None,
            };
            assert!(bad.config().is_err(), "{h}");
        }
    }

    #[test]
    fn qrn_rules_parse_and_reject_wrong_directions_and_shapes() {
        let (a, b, all) = parse_qrn_rule("duty<0.2").unwrap();
        assert_eq!(
            (a.feature, a.threshold, b, all),
            (QrnFeature::Duty, 0.2, None, true)
        );
        let (a, b, all) = parse_qrn_rule("n_high<98|frac_te>0.3").unwrap();
        assert_eq!(a.feature, QrnFeature::NHigh);
        assert_eq!(b.map(|c| c.feature), Some(QrnFeature::FracTe));
        assert!(!all);
        for bad in [
            "duty>0.2",
            "frac_te<0.3",
            "contrast>5",
            "duty<x",
            "duty<0.2&n_high<5|frac_te>1",
            "duty<0.2&n_high<5&cross_rate<3",
            "duty",
            "duty<NaN",
        ] {
            assert!(parse_qrn_rule(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn copy_guard_args_are_off_by_default_and_validated() {
        let none = CopyGuardArgs::default();
        assert_eq!(none.config().unwrap(), None);
        assert!(none.check_multi(false).is_ok());
        let on = CopyGuardArgs {
            copy_guard: true,
            ..CopyGuardArgs::default()
        };
        assert_eq!(on.config().unwrap(), Some(CopyGuardConfig::default()));
        assert!(on.check_multi(false).is_err() && on.check_multi(true).is_ok());
        let tuned = CopyGuardArgs {
            copy_guard_chars: Some(16),
            copy_guard_sim: Some(0.8),
            copy_guard_conf_chars: Some(8),
            ..on
        };
        assert_eq!(
            tuned.config().unwrap(),
            Some(CopyGuardConfig {
                window_chars: 16,
                min_sim: 0.8,
                conf_chars: 8
            })
        );
        for bad in [
            CopyGuardArgs {
                copy_guard_chars: Some(3),
                ..on
            },
            CopyGuardArgs {
                copy_guard_chars: Some(33),
                ..on
            },
            CopyGuardArgs {
                copy_guard_sim: Some(0.2),
                ..on
            },
            CopyGuardArgs {
                copy_guard_sim: Some(f64::NAN),
                ..on
            },
            CopyGuardArgs {
                copy_guard_conf_chars: Some(65),
                ..on
            },
        ] {
            assert!(bad.config().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_rule_reaches_an_engine_and_none_leaves_it_alone() {
        let engine = || {
            Engine::new(EngineConfig {
                rtty: None,
                sample_rate: 8000,
                mode: Mode::Fixed { freq_hz: 600.0 },
                decoder: DecoderKind::Classic,
                afc: true,
                emit_spectrum: false,
                capture_features: false,
                context: None,
            })
            .unwrap()
        };
        let rule = ProsignRule {
            min_conf: 0.5,
            fallback: ProsignFallback::Drop,
        };
        let mut e = engine();
        give_rule(&mut e, Some(rule));
        assert_eq!(e.prosign_rule(), Some(rule));
        give_rule(&mut e, None); // `None` does not clear: only `set_prosign_rule(None)` does
        assert_eq!(e.prosign_rule(), Some(rule));
        let mut e = engine();
        give_rule(&mut e, None);
        assert_eq!(e.prosign_rule(), None);
    }

    #[test]
    fn resolve_errors_say_what_is_wrong() {
        let e = format!("{:#}", resolve_decoder("neural", None).err().unwrap());
        assert!(e.contains("--model"), "{e}");
        let e = format!(
            "{:#}",
            resolve_decoder("neural", Some(Path::new("no/such")))
                .err()
                .unwrap()
        );
        assert!(e.contains("loading model no/such"), "{e}");
        let e = format!("{:#}", resolve_decoder("gpt", None).err().unwrap());
        assert!(e.contains("unknown decoder"), "{e}");
    }
}
