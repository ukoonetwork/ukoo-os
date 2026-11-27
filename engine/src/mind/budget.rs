//! What Fren gives up on a computer with little memory so it still fits beside the system: on an 8 GB PC the Mind,
//! memory search, hearing and the voice come to about 5.5 GB, and Windows takes 3–4 GB (SMALL-MIND-LORA.md).

use std::sync::OnceLock;

/// Under this, Fren runs lean.
const ROOMY: u64 = 12 << 30;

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

    /// How long memory search's model stays loaded after a search: lean, it leaves at once, and loading it again
    /// costs about a second of the next search.
    pub fn embedder_keep_alive(self, roomy: &'static str) -> &'static str {
        if self.lean { "0" } else { roomy }
    }

    /// Whether the Mind leaves memory while sight looks, so the two never load together.
    pub fn mind_steps_aside_for_sight(self) -> bool {
        self.lean
    }

    /// How long the sight model stays after a look.
    pub fn sight_keep_alive(self, roomy: &'static str) -> &'static str {
        if self.lean { "0" } else { roomy }
    }

    /// Parakeet's threads: on a small processor two hear faster than four while the Mind is writing (0.54 s against
    /// 0.81 s a turn on four cores, 25 Nov).
    pub fn hearing_threads(self, roomy: i32) -> i32 {
        if self.lean { 2 } else { roomy }
    }
}

#[cfg(target_os = "macos")]
fn total_memory() -> Option<u64> {
    let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(windows)]
fn total_memory() -> Option<u64> {
    crate::windows::memory().ok().map(|(total, _)| total)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn total_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = info.lines().find_map(|line| line.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_8_gb_pc_runs_lean_and_a_16_gb_mac_does_not() {
        let pc = Budget::for_memory(8 << 30);
        assert_eq!((pc.embedder_keep_alive("30m"), pc.sight_keep_alive("5m"), pc.hearing_threads(4)), ("0", "0", 2));
        assert!(pc.mind_steps_aside_for_sight());
        let mac = Budget::for_memory(16 << 30);
        assert_eq!((mac.embedder_keep_alive("30m"), mac.sight_keep_alive("5m"), mac.hearing_threads(4)), ("30m", "5m", 4));
        assert!(!mac.mind_steps_aside_for_sight());
    }

    #[test]
    fn this_computers_memory_is_read() {
        assert!(total_memory().is_some_and(|total| total > 1 << 30));
    }
}
