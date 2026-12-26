//! `cw-cli rtty export` and `rtty score`: draft-set clips for outside RTTY decoders (fldigi, MMTTY,
//! 2Tone) and scoring of their texts with the measures of `rtty bench` (T36.15, T36.18).

use crate::cmd_rtty::{exchange_ok, Ctx, CtxArgs};
use anyhow::{bail, Context, Result};
use clap::Args;
use cw_core::score::{callsign_hits, normalize_for_scoring, CerAccum};
use cw_core::token;
use cw_engine::wav::read_wav;
use cw_rtty::{decode_clip, tokens_of, Decision, RttyConfig};
use cw_sim::rtty::render;
use cw_sim::rtty_sets::{
    rtty_book, rtty_cells, rtty_clip_seeded, RttyExchange, RttySet, RTTY_SET_SEED, RTTY_VAL_SEED,
};
use cw_sim::wav::write_wav_i16;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Arguments of `rtty export`.
#[derive(Args)]
pub struct ExportArgs {
    /// Set name.
    #[arg(long)]
    set: String,
    /// Cells, comma separated (e.g. `awgn/-8,fade/0`); default all.
    #[arg(long)]
    cells: Option<String>,
    /// Clips per cell.
    #[arg(long, default_value_t = 30)]
    clips: u32,
    /// Validation seeds instead of the set's.
    #[arg(long)]
    val: bool,
    /// Output directory (WAV files and `manifest.jsonl`).
    #[arg(long)]
    out: PathBuf,
    /// Pack for programs read by hand (T36.15): one WAV per cell (clips joined by 2 s of noise at the
    /// cell's SNR), `<cell>.ref.txt` and `pack.json`, instead of one WAV per clip.
    #[arg(long)]
    concat: bool,
}

/// Noise between joined clips, seconds.
pub const PACK_GAP_S: f64 = 2.0;

/// One cell of a pack.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackCell {
    /// Cell name.
    pub cell: String,
    /// WAV file.
    pub file: String,
    /// The clips in order.
    pub clips: Vec<ManifestRow>,
}

/// One exported clip.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestRow {
    /// WAV file name in the directory.
    pub file: String,
    /// Set name.
    pub set: String,
    /// Cell name.
    pub cell: String,
    /// Clip index.
    pub clip: u32,
    /// Duration, seconds.
    pub duration_s: f64,
    /// Nominal centre of the tone pair, Hz (the field name is the one `tools/fldigi` reads).
    pub fixed_freq_hz: f64,
    /// Reference text.
    pub reference: String,
    /// Callsigns in the text.
    pub callsigns: Vec<String>,
    /// Exchange, if any.
    pub exchange: Option<RttyExchange>,
}

fn file_name(set: &str, cell: &str, clip: u32) -> String {
    let c = cell.replace('/', "_").replace('-', "m");
    format!("{set}_{c}_{clip:02}.wav")
}

/// Runs `rtty export`.
pub fn run_export(a: &ExportArgs) -> Result<()> {
    let Some(set) = RttySet::from_name(&a.set) else {
        bail!("unknown set {}", a.set);
    };
    let want: Option<Vec<String>> = a
        .cells
        .as_ref()
        .map(|c| c.split(',').map(|x| x.trim().to_string()).collect());
    let cells: Vec<_> = rtty_cells(set)
        .into_iter()
        .filter(|c| want.as_ref().is_none_or(|w| w.contains(&c.name())))
        .collect();
    if cells.is_empty() {
        bail!("no cell matches {:?}", a.cells);
    }
    std::fs::create_dir_all(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    let base = if a.val { RTTY_VAL_SEED } else { RTTY_SET_SEED };
    let book = rtty_book();
    if a.concat {
        return export_pack(a, set, &cells, base, &book);
    }
    let mut m = std::fs::File::create(a.out.join("manifest.jsonl"))?;
    let mut n = 0;
    for cell in &cells {
        for k in 0..a.clips {
            let c = rtty_clip_seeded(cell, k, &book, base);
            let (audio, l) = render(&c.scenario).map_err(|e| anyhow::anyhow!("{e}"))?;
            let file = file_name(set.name(), &c.cell, k);
            write_wav_i16(&a.out.join(&file), &audio, 8000).map_err(|e| anyhow::anyhow!("{e}"))?;
            let row = ManifestRow {
                file,
                set: c.set.clone(),
                cell: c.cell.clone(),
                clip: k,
                duration_s: l.duration_s,
                fixed_freq_hz: cw_rtty::config::RTTY_CENTER_HZ,
                reference: token::decode(&l.tokens),
                callsigns: c.callsigns.clone(),
                exchange: c.exchange.clone(),
            };
            writeln!(m, "{}", serde_json::to_string(&row)?)?;
            n += 1;
        }
    }
    println!("{n} clips written to {}", a.out.display());
    Ok(())
}

fn pack_cell_file(set: &str, cell: &str) -> String {
    format!("{set}_{}.wav", cell.replace('/', "_").replace('-', "m"))
}

fn export_pack(
    a: &ExportArgs,
    set: RttySet,
    cells: &[cw_sim::rtty_sets::RttyCell],
    base: u64,
    book: &[String],
) -> Result<()> {
    let mut pack = Vec::new();
    for cell in cells {
        let mut audio: Vec<f32> = Vec::new();
        let mut rows = Vec::new();
        let mut rng = cw_core::rng::Rng::from_seed(cw_core::rng::mix(
            base ^ 0x5041_434B ^ cell.snr_idx as u64,
        ));
        let sigma =
            cw_sim::noise::awgn_sigma(cw_sim::rtty::RttyTx::default().amplitude, cell.snr_db());
        let mut refs = String::new();
        for k in 0..a.clips {
            let c = rtty_clip_seeded(cell, k, book, base);
            // a pack joins transmissions: frame each with CR LF as RTTY macros do
            let mut scn = c.scenario.clone();
            scn.tx.crlf = true;
            let (x, l) = render(&scn).map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut gap = vec![0.0f32; (PACK_GAP_S * 8000.0) as usize];
            cw_sim::noise::add_awgn(&mut gap, sigma, &mut rng);
            audio.extend_from_slice(&gap);
            audio.extend_from_slice(&x);
            let reference = token::decode(&l.tokens);
            refs.push_str(&reference);
            refs.push('\n');
            rows.push(ManifestRow {
                file: String::new(),
                set: c.set.clone(),
                cell: c.cell.clone(),
                clip: k,
                duration_s: l.duration_s,
                fixed_freq_hz: cw_rtty::config::RTTY_CENTER_HZ,
                reference,
                callsigns: c.callsigns.clone(),
                exchange: c.exchange.clone(),
            });
        }
        let mut gap = vec![0.0f32; (PACK_GAP_S * 8000.0) as usize];
        cw_sim::noise::add_awgn(&mut gap, sigma, &mut rng);
        audio.extend_from_slice(&gap);
        let file = pack_cell_file(set.name(), &cell.name());
        write_wav_i16(&a.out.join(&file), &audio, 8000).map_err(|e| anyhow::anyhow!("{e}"))?;
        std::fs::write(a.out.join(file.replace(".wav", ".ref.txt")), &refs)?;
        pack.push(PackCell {
            cell: cell.name(),
            file,
            clips: rows,
        });
    }
    std::fs::write(
        a.out.join("pack.json"),
        serde_json::to_string_pretty(&pack)?,
    )?;
    println!("{} cells written to {}", pack.len(), a.out.display());
    Ok(())
}

/// Counts of a whole cell scored as one text: CER of the joined references against the whole
/// hypothesis; callsigns and `599 <field>` pairs as multisets (a pair or call counts at most as
/// often as it was sent).
fn score_cell_text(clips: &[ManifestRow], hyp: &str) -> Counts {
    let reference: Vec<&str> = clips.iter().map(|c| c.reference.as_str()).collect();
    let mut acc = CerAccum::default();
    acc.add(&reference.join(" "), hyp);
    let h = token::decode(&normalize_for_scoring(hyp));
    let words: Vec<&str> = h.split(' ').collect();
    let mut have: BTreeMap<String, u64> = BTreeMap::new();
    for w in &words {
        *have.entry((*w).to_string()).or_default() += 1;
    }
    for p in words.windows(2) {
        *have.entry(format!("{} {}", p[0], p[1])).or_default() += 1;
    }
    let mut k = Counts {
        clips: clips.len() as u32,
        cer_errors: acc.errors,
        cer_ref: acc.ref_len,
        ..Counts::default()
    };
    let mut take = |key: String| -> bool {
        match have.get_mut(&key) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        }
    };
    for c in clips {
        for call in &c.callsigns {
            k.calls_total += 1;
            k.calls_found += u64::from(take(call.clone()));
        }
        if let Some(ex) = &c.exchange {
            k.exch_total += 1;
            k.exch_ok += u64::from(take(format!("{} {}", ex.report, ex.field)));
        }
    }
    k
}

/// Arguments of `rtty score-pack`.
#[derive(Args)]
pub struct ScorePackArgs {
    /// The pack directory (`pack.json`, WAVs).
    #[arg(long)]
    pack: PathBuf,
    /// Texts of a program: `NAME=DIR` with one `<cell WAV name>.txt` per cell (the program's whole
    /// receive window); repeatable. Missing files are reported, not scored.
    #[arg(long = "hyp")]
    hyps: Vec<String>,
    /// Also decode the cell WAVs with our decoder (raw and with context; exchange: zone or serial).
    #[arg(long)]
    ours: bool,
    /// Squelch of our decoder: characters with a confidence below this are dropped (0 = off).
    #[arg(long, default_value_t = 0.0)]
    min_conf: f32,
    #[command(flatten)]
    sq: crate::cmd_rtty::SqArgs,
    #[command(flatten)]
    cx: CtxArgs,
}

/// Runs `rtty score-pack`.
pub fn run_score_pack(a: &ScorePackArgs) -> Result<()> {
    let p = a.pack.join("pack.json");
    let pack: Vec<PackCell> = serde_json::from_str(
        &std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?,
    )?;
    let mut systems: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    for h in &a.hyps {
        let Some((name, dir)) = h.split_once('=') else {
            bail!("--hyp wants NAME=DIR, got {h}");
        };
        let mut m = BTreeMap::new();
        for c in &pack {
            let f = Path::new(dir).join(c.file.replace(".wav", ".txt"));
            if let Ok(t) = std::fs::read_to_string(&f) {
                m.insert(c.cell.clone(), t);
            }
        }
        systems.push((name.to_string(), m));
    }
    if a.ours {
        let book = rtty_book();
        let ctx = Ctx::new(&a.cx, &book)?;
        let (mut raw, mut cx) = (BTreeMap::new(), BTreeMap::new());
        for c in &pack {
            let (x, _) = read_wav(&a.pack.join(&c.file))?;
            let (chars, _) = cw_rtty::decode_clip_opts(
                &x,
                &RttyConfig::default(),
                Decision::default(),
                a.sq.config(),
                a.sq.flywheel(),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            let chars: Vec<_> = chars
                .into_iter()
                .filter(|ch| ch.confidence >= a.min_conf)
                .collect();
            raw.insert(c.cell.clone(), token::decode(&tokens_of(&chars)));
            cx.insert(
                c.cell.clone(),
                token::decode(&ctx.tokens_split(&chars, 1.0)),
            );
        }
        systems.push(("ours-raw".into(), raw));
        systems.push(("ours-ctx".into(), cx));
    }
    println!(
        "{:<10} {:<14} {:>7} {:>7} {:>7}",
        "cell", "system", "CER%", "calls%", "exch%"
    );
    let pct = |a: u64, b: u64| {
        if b == 0 {
            "-".to_string()
        } else {
            format!("{:.1}", 100.0 * a as f64 / b as f64)
        }
    };
    for c in &pack {
        for (name, m) in &systems {
            match m.get(&c.cell) {
                Some(t) => {
                    let k = score_cell_text(&c.clips, t);
                    println!(
                        "{:<10} {:<14} {:>7} {:>7} {:>7}",
                        c.cell,
                        name,
                        pct(k.cer_errors, k.cer_ref),
                        pct(k.calls_found, k.calls_total),
                        pct(k.exch_ok, k.exch_total)
                    );
                }
                None => println!("{:<10} {:<14} (no text)", c.cell, name),
            }
        }
    }
    Ok(())
}

/// Arguments of `rtty score`.
#[derive(Args)]
pub struct ScoreArgs {
    /// Directory with the exported WAVs and `manifest.jsonl`.
    #[arg(long)]
    clips_dir: PathBuf,
    /// Texts of a decoder: `NAME=FILE.jsonl` with lines `{"file": ..., "raw": text}`; repeatable.
    #[arg(long = "hyp")]
    hyps: Vec<String>,
    /// Also decode the WAVs with our decoder (raw and with context).
    #[arg(long)]
    ours: bool,
    #[command(flatten)]
    cx: CtxArgs,
    /// Write the table as JSON here.
    #[arg(long)]
    out: Option<PathBuf>,
}

/// Counts of one (system, cell).
#[derive(Clone, Debug, Default, Serialize)]
struct Counts {
    clips: u32,
    cer_errors: u64,
    cer_ref: u64,
    calls_found: u64,
    calls_total: u64,
    exch_ok: u64,
    exch_total: u64,
}

impl Counts {
    fn add(&mut self, r: &ManifestRow, hyp: &str) {
        let mut acc = CerAccum::default();
        acc.add(&r.reference, hyp);
        // the same normalisation as the reference (SPEC §11): upper case, known characters, one space
        let h = token::decode(&normalize_for_scoring(hyp));
        let (f, t) = callsign_hits(&r.callsigns, &h);
        self.clips += 1;
        self.cer_errors += acc.errors;
        self.cer_ref += acc.ref_len;
        self.calls_found += f as u64;
        self.calls_total += t as u64;
        if let Some(ex) = &r.exchange {
            self.exch_total += 1;
            self.exch_ok += u64::from(exchange_ok(&h, &ex.report, &ex.field));
        }
    }
}

fn read_manifest(dir: &Path) -> Result<Vec<ManifestRow>> {
    let p = dir.join("manifest.jsonl");
    let text = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).context("manifest line"))
        .collect()
}

fn read_hyp(path: &Path) -> Result<BTreeMap<String, String>> {
    #[derive(Deserialize)]
    struct Row {
        file: String,
        raw: String,
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut out = BTreeMap::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let r: Row = serde_json::from_str(l).context("hypothesis line")?;
        out.insert(r.file, r.raw);
    }
    Ok(out)
}

/// Runs `rtty score`.
pub fn run_score(a: &ScoreArgs) -> Result<()> {
    let manifest = read_manifest(&a.clips_dir)?;
    let mut systems: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    for h in &a.hyps {
        let Some((name, file)) = h.split_once('=') else {
            bail!("--hyp wants NAME=FILE, got {h}");
        };
        systems.push((name.to_string(), read_hyp(Path::new(file))?));
    }
    if a.ours {
        let book = rtty_book();
        let ctx = Ctx::new(&a.cx, &book)?;
        let (mut raw, mut cx) = (BTreeMap::new(), BTreeMap::new());
        for r in &manifest {
            let (x, sr) = read_wav(&a.clips_dir.join(&r.file))?;
            if sr != 8000 {
                bail!("{}: {} Hz, expected 8000", r.file, sr);
            }
            let cfg = RttyConfig {
                center_hz: r.fixed_freq_hz,
                ..RttyConfig::default()
            };
            let (chars, _) =
                decode_clip(&x, &cfg, Decision::default()).map_err(|e| anyhow::anyhow!("{e}"))?;
            raw.insert(r.file.clone(), token::decode(&tokens_of(&chars)));
            let toks = ctx.tokens(&chars, r.exchange.as_ref().map(|e| e.kind));
            cx.insert(r.file.clone(), token::decode(&toks));
        }
        systems.push(("ours-raw".into(), raw));
        systems.push(("ours-ctx".into(), cx));
    }
    if systems.is_empty() {
        bail!("nothing to score: give --hyp and/or --ours");
    }
    let mut cells: Vec<String> = Vec::new();
    for r in &manifest {
        if !cells.contains(&r.cell) {
            cells.push(r.cell.clone());
        }
    }
    let mut table = serde_json::Map::new();
    println!(
        "{:<10} {:<14} {:>7} {:>7} {:>7} {:>8}",
        "cell", "system", "CER%", "calls%", "exch%", "missing"
    );
    for cell in cells.iter().map(Some).chain(std::iter::once(None)) {
        for (name, hyp) in &systems {
            let mut k = Counts::default();
            let mut missing = 0;
            for r in manifest
                .iter()
                .filter(|r| cell.is_none_or(|c| &r.cell == c))
            {
                match hyp.get(&r.file) {
                    Some(h) => k.add(r, h),
                    None => missing += 1,
                }
            }
            let pct = |a: u64, b: u64| {
                if b == 0 {
                    "-".to_string()
                } else {
                    format!("{:.1}", 100.0 * a as f64 / b as f64)
                }
            };
            let label = cell.map_or("all", |c| c.as_str());
            println!(
                "{:<10} {:<14} {:>7} {:>7} {:>7} {:>8}",
                label,
                name,
                pct(k.cer_errors, k.cer_ref),
                pct(k.calls_found, k.calls_total),
                pct(k.exch_ok, k.exch_total),
                missing
            );
            table.insert(format!("{label}|{name}"), serde_json::to_value(&k)?);
        }
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&table)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_text_counts_pairs_as_multisets() {
        let row = |r: &str, call: &str, field: &str| ManifestRow {
            file: String::new(),
            set: "s".into(),
            cell: "c".into(),
            clip: 0,
            duration_s: 1.0,
            fixed_freq_hz: 2210.0,
            reference: r.into(),
            callsigns: vec![call.into()],
            exchange: Some(RttyExchange {
                kind: cw_sim::rtty_sets::RttyExchangeKind::Zone,
                report: "599".into(),
                field: field.into(),
            }),
        };
        let clips = vec![
            row("TU 599 15 15 AA1A", "AA1A", "15"),
            row("TU 599 15 15 BB2B", "BB2B", "15"),
        ];
        // only one of the two `599 15` was read
        let k = score_cell_text(&clips, "TU 599 15 15 AA1A\nTU 5TT 15 BB2B");
        assert_eq!((k.exch_ok, k.exch_total, k.calls_found), (1, 2, 2));
        let k = score_cell_text(&clips, "TU 599 15 15 AA1A TU 599 15 15 BB2B");
        assert_eq!((k.exch_ok, k.cer_errors), (2, 0));
    }

    #[test]
    fn file_names_are_plain() {
        assert_eq!(
            file_name("rtty-contest-v1", "fade/-2", 3),
            "rtty-contest-v1_fade_m2_03.wav"
        );
    }

    #[test]
    fn counts_use_spec_normalisation() {
        let r = ManifestRow {
            file: "a.wav".into(),
            set: "s".into(),
            cell: "c".into(),
            clip: 0,
            duration_s: 1.0,
            fixed_freq_hz: 2210.0,
            reference: "SP9ABC 599 15 15 DL1AA".into(),
            callsigns: vec!["DL1AA".into(), "SP9ABC".into()],
            exchange: Some(RttyExchange {
                kind: cw_sim::rtty_sets::RttyExchangeKind::Zone,
                report: "599".into(),
                field: "15".into(),
            }),
        };
        let mut k = Counts::default();
        k.add(&r, "sp9abc 599 15 15\r\ndl1aa ");
        assert_eq!((k.cer_errors, k.calls_found, k.exch_ok), (0, 2, 1));
        let mut k = Counts::default();
        k.add(&r, "SP9ABC TOO QE");
        assert_eq!((k.calls_found, k.exch_ok), (1, 0));
    }
}
