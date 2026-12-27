//! One admission check per load. The iGPU shares physical memory with the host.
use std::{fs::File, io::Read, path::Path};

const MIB: u64 = 1 << 20;
const HEADROOM: u64 = 4096 * MIB;
const STAGING: u64 = 256 * MIB;

fn read(path: impl AsRef<Path>) -> Option<String> {
    let mut text = String::new();
    let n = File::open(path)
        .ok()?
        .take(16384)
        .read_to_string(&mut text)
        .ok()?;
    (n < 16384).then_some(text)
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_whitespace()
        .next()
}

fn kib(text: &str, key: &str) -> Option<u64> {
    field(text, key)?.parse::<u64>().ok()?.checked_mul(1024)
}

fn process_limit() -> Option<u64> {
    let limits = read("/proc/self/limits")?;
    let status = read("/proc/self/status")?;
    let mut cap = u64::MAX;
    for (key, used) in [
        ("Max address space", "VmSize:"),
        ("Max data size", "VmData:"),
    ] {
        let soft = field(&limits, key)?;
        if soft != "unlimited" {
            cap = cap.min(
                soft.parse::<u64>()
                    .ok()?
                    .saturating_sub(kib(&status, used)?),
            );
        }
    }
    Some(cap)
}

fn cgroup_limit(unknown: u64) -> Option<u64> {
    let groups = read("/proc/self/cgroup").unwrap_or_default();
    let Some(path) = groups.lines().find_map(|line| line.strip_prefix("0::/")) else {
        return Some(unknown);
    };
    if path.split('/').any(|part| matches!(part, "." | "..")) || path.starts_with('/') {
        return Some(unknown);
    }
    let root = Path::new("/sys/fs/cgroup");
    let group = root.join(path);
    let mut cap = u64::MAX;
    for dir in group.ancestors().take_while(|p| p.starts_with(root)) {
        // The global root has no memory controller files on an unconfined host.
        let Some(max) = read(dir.join("memory.max")) else {
            // Flatpak can hide the controller hierarchy. Still inspect every
            // visible ancestor and never discard an already observed limit.
            if dir != root || !root.join("cgroup.controllers").is_file() {
                cap = cap.min(unknown);
            }
            continue;
        };
        if max.trim() != "max" {
            let current = read(dir.join("memory.current"))?;
            cap = cap.min(
                max.trim()
                    .parse::<u64>()
                    .ok()?
                    .saturating_sub(current.trim().parse().ok()?),
            );
        }
    }
    Some(cap)
}

pub(crate) struct Budget {
    pub(crate) shared: u64,
    device: u64,
}

impl Budget {
    pub fn read(gpu: Option<(u64, u64)>) -> Option<Self> {
        let meminfo = read("/proc/meminfo")?;
        let available = kib(&meminfo, "MemAvailable:")?;
        // If cgroup limits are hidden, cap the worker at half of physical
        // RAM. Available memory, headroom and process limits still apply.
        let unknown = kib(&meminfo, "MemTotal:")? / 2;
        let limit = process_limit()?.min(cgroup_limit(unknown)?);
        Some(Self::new(available, limit, gpu))
    }

    fn new(available: u64, limit: u64, gpu: Option<(u64, u64)>) -> Self {
        let shared = available
            .saturating_sub(HEADROOM)
            .min(limit)
            .saturating_sub(STAGING);
        // ggml reports heap size as free when VK_EXT_memory_budget is absent.
        let device = match gpu {
            Some((free, total)) if free < total => free,
            Some((free, total)) if free == total => total / 2,
            _ => 0,
        }
        .saturating_sub(STAGING);
        Self { shared, device }
    }

    pub fn fits(&self, shared: u64, device: u64) -> bool {
        shared != 0 && shared <= self.shared && device <= self.device
    }
}

// After the full probe, at most nine smaller metadata-only estimates
// for the supported 256 blocks plus the output layer.
pub(crate) fn largest(mut high: u32, mut fits: impl FnMut(u32) -> bool) -> Option<u32> {
    let mut low = 0;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if fits(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    (low > 0).then_some(low)
}

#[test]
fn shared_pool_and_retry_limits() {
    let gib = 1024 * MIB;
    let budget = Budget::new(8 * gib, u64::MAX, Some((3 * gib, 8 * gib)));
    assert!(budget.fits(3 * gib, 2 * gib));
    assert!(!budget.fits(4 * gib, gib));
    assert!(!budget.fits(3 * gib, 3 * gib));
    assert!(Budget::new(12 * gib, 16 * gib / 2, None).fits(6 * gib, 0));
    assert!(!Budget::new(8 * gib, 16 * gib / 2, None).fits(6 * gib, 0));
    assert!(!Budget::new(16 * gib, gib, None).fits(gib, 0));
    assert!(!Budget::new(HEADROOM, u64::MAX, None).fits(1, 0));
    assert!(!Budget::new(8 * gib, u64::MAX, Some((0, gib))).fits(gib, 1));
    assert_eq!(largest(257, |n| n <= 17), Some(17));
    assert_eq!(largest(8, |_| true), Some(8));
    assert_eq!(largest(8, |_| false), None);
}
