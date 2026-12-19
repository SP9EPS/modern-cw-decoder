//! Prints the input devices, opens the default one and shows the level every 0.5 s.

use cw_audio::{list_input_devices, Capture};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for d in list_input_devices()? {
        println!(
            "{}{}",
            d.name,
            if d.is_default { "  (default)" } else { "" }
        );
    }
    let (capture, mut rx) = Capture::start(None)?;
    println!("capturing at {} Hz", capture.sample_rate());
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let (mut sum, mut n) = (0.0f64, 0usize);
        while let Ok(s) = rx.pop() {
            sum += f64::from(s) * f64::from(s);
            n += 1;
        }
        let rms = if n > 0 { (sum / n as f64).sqrt() } else { 0.0 };
        println!(
            "{:7.1} dBFS  ({n} samples, overruns {})",
            20.0 * rms.max(1e-9).log10(),
            capture.overruns()
        );
        if let Some(e) = capture.last_error() {
            eprintln!("stream error: {e}");
        }
    }
}
