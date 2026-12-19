//! `cw-cli contests`: prints the contest catalogue (T10.7).

use anyhow::{Context, Result};
use clap::Args;
use cw_lang::{Catalogue, ExchangeFormat};
use std::path::{Path, PathBuf};

/// Arguments of `contests`.
#[derive(Args)]
pub struct ContestsArgs {
    /// Catalogue file.
    #[arg(long, default_value = DEFAULT_CATALOGUE)]
    pub file: PathBuf,
    /// The operator's own entries, merged over the catalogue (same format).
    #[arg(long)]
    pub user_file: Option<PathBuf>,
}

/// Default catalogue path (relative to the repository root).
pub const DEFAULT_CATALOGUE: &str = "contests/contests.json";

/// Loads the catalogue and the optional user file (user entries override by `id`).
pub fn load(file: &Path, user_file: Option<&Path>) -> Result<Catalogue> {
    let mut cat =
        Catalogue::from_file(file).with_context(|| format!("catalogue {}", file.display()))?;
    if let Some(u) = user_file {
        let user = Catalogue::from_file(u).with_context(|| format!("user file {}", u.display()))?;
        cat.merge_user(user);
    }
    Ok(cat)
}

fn describe(f: &ExchangeFormat) -> String {
    match f {
        ExchangeFormat::RstZone => "zone".into(),
        ExchangeFormat::RstSerial => "serial".into(),
        ExchangeFormat::RstAny => "any".into(),
        ExchangeFormat::RstItuZone => "itu_zone".into(),
        ExchangeFormat::RstPower => "power".into(),
        ExchangeFormat::RstAge => "age".into(),
        ExchangeFormat::RstList(l) => format!("list({})", l.len()),
        ExchangeFormat::OneOf(v) => v.iter().map(describe).collect::<Vec<_>>().join(" | "),
        ExchangeFormat::AllOf(v) => v.iter().map(describe).collect::<Vec<_>>().join(" + "),
    }
}

/// Print one line per contest: `id<TAB>name<TAB>exchange<TAB>verified|UNVERIFIED`.
pub fn run(a: &ContestsArgs) -> Result<()> {
    let cat = load(&a.file, a.user_file.as_deref())?;
    for e in &cat.entries {
        let v = e.verified.as_deref().unwrap_or("UNVERIFIED");
        println!("{}\t{}\t{}\t{v}", e.id, e.name, describe(&e.exchange));
    }
    for (n, m) in &cat.errors {
        eprintln!("entry {n}: {m}");
    }
    Ok(())
}
