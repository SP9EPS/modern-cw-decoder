//! Measurement of the waterfall pyramid (T43.3a, `docs/results/t433a-pomiar-piramidy.md`): build time, index size, peak
//! memory, tile read time and the detail from the file. Not part of the program; run with `--release`.
//!
//! ```text
//! pyramid_bench build FILE [--threads N] [--cache DIR]      one pass: statistics and pyramid (to DIR, or to memory)
//! pyramid_bench tiles FILE --cache DIR [--count N]          read N distinct tiles of the index in DIR, one by one
//! pyramid_bench live FILE --cache DIR [--seconds S]         the detail of S seconds of the whole band from the file
//! pyramid_bench tile-file SRC OUT --bytes N                 OUT = the data of SRC repeated to at least N bytes
//! ```

use cw_iq::iqfile::{IqReader, HEADER_LEN};
use cw_iq::progress::Flow;
use cw_iq::pyramid::{
    build, plan_levels, CacheKey, DirStore, LiveDetail, MemStore, Opened, Plane, TileStore, View,
};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Instant;

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn status_kb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() -> R<()> {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("");
    let file = PathBuf::from(args.get(2).cloned().unwrap_or_default());
    match cmd {
        "build" => {
            let threads: usize = arg(&args, "--threads")
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            let reader = IqReader::open(&file)?;
            let m = reader.meta().clone();
            let file_bytes = std::fs::metadata(&file)?.len();
            let rss0 = status_kb("VmRSS:");
            let t = Instant::now();
            let (meta, disk) = if let Some(dir) = arg(&args, "--cache") {
                let key = CacheKey::of_file(&file)?;
                let mut ds = DirStore::create(&PathBuf::from(dir), &key)?;
                let (meta, _) = build(reader, threads, &mut ds, &mut |_| Flow::Continue)?;
                (meta, ds.disk_bytes())
            } else {
                let mut ds = MemStore::new();
                let (meta, _) = build(reader, threads, &mut ds, &mut |_| Flow::Continue)?;
                (meta, ds.bytes())
            };
            let secs = t.elapsed().as_secs_f64();
            let real_s = m.frames as f64 / f64::from(m.sample_rate);
            println!(
                "{{\"cmd\":\"build\",\"rate\":{},\"format\":\"{}\",\"frames\":{},\"real_s\":{:.1},\"file_bytes\":{},\"threads\":{},\"build_s\":{:.3},\"x_real_time\":{:.1},\"Mframes_per_s\":{:.2},\"index_bytes\":{},\"index_pct\":{:.2},\"offset_db\":{:.2},\"levels\":{},\"rss_before_kb\":{},\"hwm_after_kb\":{},\"hwm_increase_mib\":{:.1}}}",
                m.sample_rate,
                m.format.name(),
                m.frames,
                real_s,
                file_bytes,
                threads,
                secs,
                real_s / secs,
                m.frames as f64 / secs / 1e6,
                disk,
                100.0 * disk as f64 / file_bytes as f64,
                meta.offset_db,
                meta.levels.len(),
                rss0,
                status_kb("VmHWM:"),
                (status_kb("VmHWM:") as f64 - rss0 as f64) / 1024.0,
            );
        }
        "tiles" => {
            let count: usize = arg(&args, "--count")
                .and_then(|v| v.parse().ok())
                .unwrap_or(200);
            let dir = PathBuf::from(arg(&args, "--cache").ok_or("--cache DIR")?);
            let key = CacheKey::of_file(&file)?;
            let Opened::Ready(mut ds, meta) = DirStore::open_or_create(&dir, &key)? else {
                return Err("no index".into());
            };
            let mut all = Vec::new();
            for l in &meta.levels {
                for tr in 0..l.tile_rows() {
                    for tc in 0..l.tile_cols() {
                        all.push((l.id, tr, tc));
                    }
                }
            }
            // a spread of distinct tiles: every k-th
            let k = (all.len() / count.max(1)).max(1);
            let pick: Vec<_> = all.iter().copied().step_by(k).take(count).collect();
            let mut ms: Vec<f64> = Vec::new();
            for (id, tr, tc) in &pick {
                let t = Instant::now();
                let tile = ds.get(*id, *tr, *tc)?;
                ms.push(t.elapsed().as_secs_f64() * 1e3);
                assert!(tile.is_some());
            }
            ms.sort_by(f64::total_cmp);
            println!(
                "{{\"cmd\":\"tiles\",\"tiles_in_index\":{},\"read\":{},\"median_ms\":{:.3},\"p95_ms\":{:.3},\"max_ms\":{:.3}}}",
                all.len(),
                ms.len(),
                ms[ms.len() / 2],
                ms[(ms.len() * 95 / 100).min(ms.len() - 1)],
                ms[ms.len() - 1]
            );
        }
        "live" => {
            let secs: f64 = arg(&args, "--seconds")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60.0);
            let dir = PathBuf::from(arg(&args, "--cache").ok_or("--cache DIR")?);
            let key = CacheKey::of_file(&file)?;
            let Opened::Ready(mut ds, meta) = DirStore::open_or_create(&dir, &key)? else {
                return Err("no index".into());
            };
            let fs = f64::from(meta.geometry.sample_rate);
            let view = View {
                t0_s: 10.0,
                t1_s: 10.0 + secs,
                f0_hz: -fs / 2.0,
                f1_hz: fs / 2.0,
                px_time: 600,
                px_freq: 1000,
                plane: Plane::Mean,
            };
            let mut reader = IqReader::open(&file)?;
            let t = Instant::now();
            let mut live = LiveDetail::new(&meta, &view)?;
            let grid = loop {
                if let Some(g) = live.step(&mut reader, &meta, &mut ds, 64)? {
                    break g;
                }
            };
            let secs_taken = t.elapsed().as_secs_f64();
            let rows = live.progress().1;
            println!(
                "{{\"cmd\":\"live\",\"view_s\":{secs},\"rows\":{rows},\"seconds\":{secs_taken:.3},\"nonzero_pixels\":{}}}",
                grid.codes.iter().filter(|&&c| c > 0).count()
            );
        }
        "plan" => {
            let rate: u32 = arg(&args, "--rate")
                .and_then(|v| v.parse().ok())
                .unwrap_or(96_000);
            let secs: u64 = arg(&args, "--seconds")
                .and_then(|v| v.parse().ok())
                .unwrap_or(3600);
            let g = cw_iq::pyramid::Geometry {
                sample_rate: rate,
                n: cw_iq::spectrum::fft_len(rate)?,
                hop: cw_iq::spectrum::fft_len(rate)? / 4,
                frames: u64::from(rate) * secs,
                base_rows: 0,
                center_hz: None,
                start_unix: None,
                usable_hz: 0.48 * f64::from(rate),
            };
            let mut g = g;
            g.base_rows = (g.frames - g.n as u64) / g.hop as u64 + 1;
            let lv = plan_levels(&g);
            println!(
                "{{\"cmd\":\"plan\",\"rate\":{rate},\"seconds\":{secs},\"levels\":{},\"index_bytes\":{}}}",
                lv.len(),
                cw_iq::pyramid::index_bytes(&lv)
            );
        }
        "tile-file" => {
            let out = PathBuf::from(args.get(3).ok_or("OUT")?);
            let want: u64 = arg(&args, "--bytes").ok_or("--bytes N")?.parse()?;
            let mut src = Vec::new();
            std::fs::File::open(&file)?.read_to_end(&mut src)?;
            let (head, data) = src.split_at(HEADER_LEN);
            let mut head = head.to_vec();
            // an unfinalized header: the length of the file is the length of the data
            for off in [4usize, 68, 248] {
                head[off..off + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            }
            let mut f = std::io::BufWriter::new(std::fs::File::create(&out)?);
            f.write_all(&head)?;
            let mut n = HEADER_LEN as u64;
            while n < want {
                f.write_all(data)?;
                n += data.len() as u64;
            }
            f.flush()?;
            println!("{{\"cmd\":\"tile-file\",\"bytes\":{n}}}");
        }
        _ => return Err("usage: pyramid_bench build|tiles|live|plan|tile-file ...".into()),
    }
    Ok(())
}
