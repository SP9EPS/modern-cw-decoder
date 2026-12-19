//! The one function of this crate that needs `unsafe`: clearing the upper halves of the AVX
//! registers after a run of the model.

/// Leaves the upper halves of the AVX registers clear after a run of the model (T44.24, T44.25). The matrix kernels of
/// `tract-linalg` 0.23.10 are assembly that uses the wide registers and returns without `vzeroupper`. On many x86-64 processors
/// every later switch between code without the VEX prefix (this program) and code with it (the mathematical functions and
/// `memcpy` of the C library) then waits: measured 2026-12-12 on the session machine, `exp` took 180 ns instead of 3 ns, which
/// made the softmax of the greedy decoder cost a tenth of the whole decoding of a track. The instruction changes no number
/// anywhere. Without AVX the function does nothing; `is_x86_feature_detected!` asks the processor once and afterwards reads a
/// value the standard library keeps, so the check costs a load and a branch.
#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
pub(crate) fn clear_vector_state() {
    if std::is_x86_feature_detected!("avx") {
        // SAFETY: `_mm256_zeroupper` needs a processor with AVX, which the line above has just checked. The instruction only
        // zeroes bits 128 and up of the vector registers; code compiled without AVX (this crate, on every x86-64 target the
        // project builds for) keeps no value there, and code compiled with AVX must itself assume that any call clears them
        // (they are not preserved across calls in any x86-64 calling convention). It reads and writes no memory.
        unsafe { core::arch::x86_64::_mm256_zeroupper() }
    }
}

/// See the x86-64 version: nothing to clear elsewhere.
#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn clear_vector_state() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn clearing_twice_and_before_any_model_is_harmless() {
        let x: Vec<f32> = (0..64).map(|i| i as f32 * 0.25).collect();
        let before: f32 = x.iter().sum();
        clear_vector_state();
        clear_vector_state();
        let after: f32 = x.iter().sum();
        assert_eq!(before.to_bits(), after.to_bits());
    }

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// Counts, in the code of `src` (line comments cut off), the uses of the keyword and of the lint that allows it. The words
    /// are built at run time so that this file does not count itself.
    fn scan(src: &str) -> (usize, usize) {
        let kw = ["un", "safe"].concat();
        let lint = format!("{kw}_code");
        let (mut uses, mut allows) = (0, 0);
        for line in src.lines() {
            let code = line.split("//").next().unwrap_or("");
            for w in code.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                uses += usize::from(w == kw);
                allows += usize::from(w == lint);
            }
        }
        (uses, allows)
    }

    #[test]
    fn the_scan_counts_code_and_not_comments() {
        let kw = ["un", "safe"].concat();
        assert_eq!(scan(&format!("// {kw}\n/// {kw} {kw}_code\n")), (0, 0));
        assert_eq!(
            scan(&format!("#[allow({kw}_code)]\nfn f() {{ {kw} {{ g() }} }}")),
            (1, 1)
        );
    }

    #[test]
    fn the_one_unsafe_block_is_the_only_one_in_the_crate() {
        // the crate's lint is `deny`, which an `allow` anywhere could undo (`forbid` cannot be used with the one exception), so
        // the sources are scanned: one use of the keyword and one `allow` of the lint, both in this file
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(
            files.len() >= 9,
            "the scan found the sources: {}",
            files.len()
        );
        let mut found = Vec::new();
        for f in &files {
            let text = std::fs::read_to_string(f).unwrap();
            let (uses, allows) = scan(&text);
            if (uses, allows) != (0, 0) {
                let name = f.file_name().unwrap().to_string_lossy().into_owned();
                found.push((name, uses, allows));
            }
        }
        assert_eq!(found, [("vecstate.rs".to_string(), 1, 1)]);
    }
}
