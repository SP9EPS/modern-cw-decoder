//! Decoder budgets for the local receiver and the multi-band skimmer.

/// Default and maximum simultaneous decoder counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Budget {
    /// The automatic setting.
    pub default: usize,
    /// The largest user-selectable setting.
    pub max: usize,
}

impl Budget {
    /// The budget for one SDR band.
    pub const fn band(cores: usize) -> Self {
        match cores {
            0..=3 => Self {
                default: 32,
                max: 64,
            },
            4..=7 => Self {
                default: 128,
                max: 256,
            },
            _ => Self {
                default: 256,
                max: 512,
            },
        }
    }

    /// The shared budget for all skimmer bands.
    pub const fn skimmer(cores: usize) -> Self {
        match cores {
            0..=3 => Self {
                default: 226,
                max: 226,
            },
            4..=7 => Self {
                default: 512,
                max: 768,
            },
            _ => Self {
                default: 1024,
                max: 1536,
            },
        }
    }
}

/// Background decoding workers for one SDR band, allowing for the UI and the second opinion.
pub const fn band_workers(cores: usize) -> usize {
    match cores {
        0..=3 => 0,
        4..=8 => cores - 2,
        _ => 7,
    }
}

/// Physical cores available to the process, bounded by the scheduler's parallelism. Nothing is started to find them: Linux reads `/sys`, an
/// x86_64 processor elsewhere says its threads per core itself, and no other processor has more than one. When the topology of Linux cannot
/// be read, use at most two cores.
pub fn local_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        let available = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        physical_cores(available).unwrap_or(2).clamp(1, available)
    })
}

#[cfg(target_os = "linux")]
fn physical_cores(_available: usize) -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))?;
    let mut groups = std::collections::BTreeSet::new();
    for range in allowed.trim().split(',') {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        for cpu in first.parse::<usize>().ok()?..=last.parse::<usize>().ok()? {
            let group = std::fs::read_to_string(format!(
                "/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list"
            ))
            .ok()?;
            groups.insert(group);
        }
    }
    Some(groups.len())
}

#[cfg(not(target_os = "linux"))]
fn physical_cores(available: usize) -> Option<usize> {
    Some(cores_of(available, threads_per_core()))
}

/// The cores behind `available` threads with `threads_per_core` threads each, rounded up; 0 counts as 1.
#[cfg(any(test, not(target_os = "linux")))]
fn cores_of(available: usize, threads_per_core: usize) -> usize {
    available.div_ceil(threads_per_core.max(1))
}

/// Threads of one core as the processor says it (leaf 0x0B, subleaf 0, `ebx` bits 0–15); 1 when it does not say.
#[cfg(all(target_arch = "x86_64", any(test, not(target_os = "linux"))))]
fn threads_per_core() -> usize {
    use std::arch::x86_64::{__cpuid, __cpuid_count};
    if __cpuid(0).eax < 0x0B {
        return 1;
    }
    match __cpuid_count(0x0B, 0).ebx & 0xFFFF {
        0 => 1,
        n => n as usize,
    }
}

/// Every other processor (ARM has no two threads per core).
#[cfg(all(not(target_arch = "x86_64"), any(test, not(target_os = "linux"))))]
fn threads_per_core() -> usize {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_are_the_threads_divided_by_the_threads_of_a_core() {
        for (threads, per_core, cores) in [
            (16, 2, 8),
            (20, 2, 10),
            (4, 1, 4),
            (3, 2, 2),
            (1, 2, 1),
            (8, 0, 8),
        ] {
            assert_eq!(cores_of(threads, per_core), cores, "{threads}/{per_core}");
        }
        assert!(threads_per_core() >= 1);
    }

    #[test]
    fn budgets_change_at_four_and_eight_cores() {
        for (cores, band, skim) in [
            (2, (32, 64), (226, 226)),
            (3, (32, 64), (226, 226)),
            (4, (128, 256), (512, 768)),
            (7, (128, 256), (512, 768)),
            (8, (256, 512), (1024, 1536)),
            (16, (256, 512), (1024, 1536)),
        ] {
            let b = Budget::band(cores);
            let s = Budget::skimmer(cores);
            assert_eq!((b.default, b.max), band);
            assert_eq!((s.default, s.max), skim);
            assert!(band_workers(cores) < cores);
        }
        assert!(
            local_cores()
                <= std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
        );
    }
}
