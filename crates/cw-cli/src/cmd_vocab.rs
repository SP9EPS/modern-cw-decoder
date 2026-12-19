//! `cw-cli vocab`: prints the token table (used to check the Python copy).

use anyhow::Result;
use cw_core::consts::VOCAB;
use cw_core::token::{token_str, SPACE};
use std::io::Write;

/// Print 49 lines `id<TAB>text` (blank has an empty text, space is printed as `SPACE`).
pub fn run() -> Result<()> {
    let mut out = std::io::stdout().lock();
    for id in 0..VOCAB as u8 {
        let text = if id == SPACE {
            "SPACE"
        } else {
            token_str(id).unwrap_or("")
        };
        match writeln!(out, "{id}\t{text}") {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return Ok(()),
            r => r?,
        }
    }
    Ok(())
}
