#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Command-line tools for the CW decoder project: the product commands.

mod cmd_bridge;
mod cmd_bridge_sdr;
mod cmd_gate;
mod cmd_gen;
mod cmd_listen;
mod cmd_perf;
#[cfg(feature = "audio")]
mod cmd_record;
mod cmd_rig;
mod cmd_rtty;
mod cmd_rtty_cmp;
mod cmd_sdr;
mod cmd_selftest;
mod cmd_skim;
mod cmd_vocab;
mod perf_soak;

use clap::{Parser, Subcommand};
use cw_cli::{cmd_bench, cmd_contests, cmd_decode, cmd_log_check};

#[derive(Parser)]
#[command(name = "cw-cli", version, about = "CW decoder tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate simulated clips (WAV + labels JSON).
    Gen(cmd_gen::GenArgs),
    /// Decode a WAV file.
    Decode(cmd_decode::DecodeArgs),
    /// Decode live sound card input (or a WAV file) continuously.
    Listen(cmd_listen::ListenArgs),
    /// Measure decoder quality on the benchmark suite.
    Bench(cmd_bench::BenchArgs),
    /// Check decoder quality against a stored baseline.
    Gate(cmd_gate::GateArgs),
    /// Check that decoder A is not worse than decoder B (gate files).
    GateCompare(cmd_gate::GateCompareArgs),
    /// Compare two `perf --json` results.
    PerfCompare(cmd_perf::PerfCompareArgs),
    /// Check that the program works on this machine.
    Selftest(cmd_selftest::SelftestArgs),
    /// Measure CPU cost of the whole decoding path.
    Perf(cmd_perf::PerfArgs),
    /// Record the sound card input to a WAV file.
    #[cfg(feature = "audio")]
    Record(cmd_record::RecordArgs),
    /// Print the contest catalogue.
    Contests(cmd_contests::ContestsArgs),
    /// After a contest: the callsigns logged in N1MM against the ones the program read (session logs).
    LogCheck(cmd_log_check::LogCheckArgs),
    /// Radio: read the frequency, mode and PTT, or set the frequency (M40).
    Rig(cmd_rig::RigArgs),
    /// The bridge between the web page and the radio (M40, T40.11c): `/api/rig/*` on 127.0.0.1.
    Bridge(cmd_bridge::BridgeArgs),
    /// Live IQ reception: list, info, watch, record, decode (M44).
    Sdr(cmd_sdr::SdrArgs),
    /// Skimmer: many bands into daily files of spots, from IQ files or live sources.
    Skim(cmd_skim::SkimArgs),
    /// RTTY: decode a WAV file, measure on the draft sets (M36).
    Rtty(cmd_rtty::RttyArgs),
    /// Print the token table.
    Vocab,
}

/// Whether a panic message is `print!` failing because the reader of a pipe went away (`cw-cli ... | head`).
fn is_closed_pipe(msg: &str) -> bool {
    msg.contains("failed printing to std")
        && (msg.contains("Broken pipe") || msg.contains("os error 232"))
}

/// Ends quietly (exit code 141, as a shell reports a process killed by SIGPIPE) when the reader of the output has gone;
/// every other panic is reported as before.
fn install_pipe_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if is_closed_pipe(msg) {
            std::process::exit(141);
        }
        previous(info);
    }));
}

fn main() -> anyhow::Result<()> {
    install_pipe_hook();
    match Cli::parse().command {
        Command::Gen(args) => cmd_gen::run(&args),
        Command::Decode(args) => cmd_decode::run(&args),
        Command::Listen(args) => cmd_listen::run(&args),
        Command::Bench(args) => cmd_bench::run(&args),
        Command::Gate(args) => cmd_gate::run(&args),
        Command::GateCompare(args) => cmd_gate::run_compare(&args),
        Command::PerfCompare(args) => cmd_perf::run_compare(&args),
        Command::Selftest(args) => cmd_selftest::run(&args),
        Command::Perf(args) => cmd_perf::run(&args),
        #[cfg(feature = "audio")]
        Command::Record(args) => cmd_record::run(&args),
        Command::Contests(args) => cmd_contests::run(&args),
        Command::LogCheck(args) => cmd_log_check::run(&args),
        Command::Rig(args) => cmd_rig::run(&args),
        Command::Bridge(args) => cmd_bridge::run(&args),
        Command::Sdr(args) => cmd_sdr::run(&args),
        Command::Skim(args) => cmd_skim::run(&args),
        Command::Rtty(args) => cmd_rtty::run(&args),
        Command::Vocab => cmd_vocab::run(),
    }
}

#[cfg(test)]
mod tests {
    use super::is_closed_pipe;

    #[test]
    fn only_a_closed_pipe_ends_quietly() {
        assert!(is_closed_pipe(
            "failed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(is_closed_pipe(
            "failed printing to stderr: Broken pipe (os error 32)"
        ));
        assert!(!is_closed_pipe(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!is_closed_pipe("index out of bounds"));
    }
}
