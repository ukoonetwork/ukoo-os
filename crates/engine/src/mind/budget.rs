//! What Fren gives up on a computer with little memory so it still fits beside the system: on an 8 GB PC the Mind,
//! memory search, hearing and the voice come to about 5.5 GB, and Windows takes 3–4 GB.

use std::sync::OnceLock;

/// Under this, Fren runs lean.
const ROOMY: u64 = 12 << 30;

/// A Mind bigger than this isn't locked in memory: on 8 GB it would leave too little for everything else.
const SMALL_MIND: u64 = 3 << 29;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    lean: bool,
}

impl Budget {
    pub fn for_memory(total: u64) -> Budget {
        Budget { lean: total < ROOMY }
    }

    /// This computer's, read once. `UKOO_LOW_MEMORY=on` or `off` decides instead, to try either on any computer.
    pub fn here() -> Budget {
        static HERE: OnceLock<Budget> = OnceLock::new();
        *HERE.get_or_init(|| match std::env::var("UKOO_LOW_MEMORY").as_deref() {
            Ok("on") => Budget { lean: true },
            Ok("off") => Budget { lean: false },
            _ => total_memory().map_or(Budget { lean: false }, Budget::for_memory),
        })
    }

    /// Whether the Mind leaves memory while sight looks, so the two never load together.
    pub fn mind_steps_aside_for_sight(self) -> bool {
        self.lean
    }

    /// Whether sight's model leaves memory as soon as it has described the photo.
    pub fn sight_unloads_after_a_look(self) -> bool {
        self.lean
    }

    /// Whether the Mind's server reads its weights straight from the file, rather than keeping a second copy for the processor.
    pub fn mind_reads_weights_from_the_file(self) -> bool {
        self.lean
    }

    /// Whether a Mind of this many bytes is locked in memory. Idle between two replies, it's what Windows drops first when
    /// another program needs room, and the next reply waits for the disk.
    pub fn mind_locked(self, bytes: u64, windows: bool) -> bool {
        self.lean && windows && bytes <= SMALL_MIND
    }

    /// The MiB of prompts the Mind's server keeps read beside the one in use. A long talk fills the cache to its cap, and
    /// on 8 GB that pushed the Mind's own pages out to disk.
    pub fn prompt_cache_mib(self) -> u32 {
        if self.lean { 256 } else { 2048 }
    }

    /// Parakeet's threads: on a small processor two hear faster than four while the Mind is writing (0.54 s against
    /// 0.81 s a turn on four cores).
    pub fn hearing_threads(self, roomy: i32) -> i32 {
        if self.lean { 2 } else { roomy }
    }
}

/// The `computer:` line at each start, so a log says which build and computer it came from; nothing that names either.
pub fn computer_line(version: &str, os: &str, arch: &str, threads: Option<usize>, total: Option<u64>) -> String {
    let threads = threads.map_or("? threads".to_string(), |n| format!("{n} threads"));
    let memory = total.map_or("? GB".to_string(), |bytes| format!("{} GB", (bytes + (1 << 29)) >> 30));
    let lean = if total.is_some_and(|total| Budget::for_memory(total).lean) { "on" } else { "off" };
    format!("computer: Ukoo {version} · {os} {arch} · {threads} · {memory} · lean {lean}")
}

/// This computer's `computer:` line.
pub fn computer_here() -> String {
    let threads = std::thread::available_parallelism().ok().map(usize::from);
    computer_line(env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, threads, total_memory())
}

/// The share of memory free now, in percent, as the system counts it; for the log.
pub fn free_percent() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "kern.memorystatus_level"]).output().ok()?;
        String::from_utf8_lossy(&output.stdout).trim().parse().ok()
    }
    #[cfg(windows)]
    {
        crate::windows::memory().ok().map(|(_, free)| free)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let info = std::fs::read_to_string("/proc/meminfo").ok()?;
        let field = |name: &str| -> Option<u64> {
            info.lines().find_map(|line| line.strip_prefix(name))?.trim().trim_end_matches("kB").trim().parse().ok()
        };
        Some((field("MemAvailable:")? * 100 / field("MemTotal:")?.max(1)) as u32)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn total_memory() -> Option<u64> {
    let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(windows)]
pub(crate) fn total_memory() -> Option<u64> {
    crate::windows::memory().ok().map(|(total, _)| total)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn total_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = info.lines().find_map(|line| line.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_small_mind_on_a_small_windows_pc_is_locked_in_memory() {
        let (small, big) = (1_107_408_736, 2_497_278_944);
        let (lean, roomy) = (Budget::for_memory(8 << 30), Budget::for_memory(16 << 30));
        assert!(lean.mind_locked(small, true));
        assert!(!lean.mind_locked(big, true) && !roomy.mind_locked(small, true) && !lean.mind_locked(small, false));
    }

    #[test]
    fn a_lean_mind_keeps_a_smaller_prompt_cache() {
        let (lean, roomy) = (Budget::for_memory(8 << 30), Budget::for_memory(24 << 30));
        assert_eq!((lean.prompt_cache_mib(), roomy.prompt_cache_mib()), (256, 2048));
    }

    #[test]
    fn an_8_gb_pc_runs_lean_and_a_16_gb_mac_does_not() {
        let pc = Budget::for_memory(8 << 30);
        assert_eq!((pc.sight_unloads_after_a_look(), pc.hearing_threads(4)), (true, 2));
        assert!(pc.mind_steps_aside_for_sight() && pc.mind_reads_weights_from_the_file());
        let mac = Budget::for_memory(16 << 30);
        assert_eq!((mac.sight_unloads_after_a_look(), mac.hearing_threads(4)), (false, 4));
        assert!(!mac.mind_steps_aside_for_sight() && !mac.mind_reads_weights_from_the_file());
    }

    #[test]
    fn the_computer_line_names_the_build_and_machine_and_nothing_more() {
        let pc = computer_line("0.0.5", "windows", "x86_64", Some(12), Some(16 * (1 << 30) - (300 << 20)));
        assert_eq!(pc, "computer: Ukoo 0.0.5 · windows x86_64 · 12 threads · 16 GB · lean off");
        assert_eq!(
            computer_line("0.0.5", "linux", "aarch64", None, None),
            "computer: Ukoo 0.0.5 · linux aarch64 · ? threads · ? GB · lean off"
        );
        assert!(computer_line("0.0.5", "windows", "x86_64", Some(4), Some(8 << 30)).ends_with("8 GB · lean on"));
    }

    #[test]
    fn this_computers_memory_is_read() {
        assert!(total_memory().is_some_and(|total| total > 1 << 30));
        assert!(free_percent().is_some_and(|free| free <= 100));
    }
}
