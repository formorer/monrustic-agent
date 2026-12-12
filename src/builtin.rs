//! Built-in checks: CPU, memory, swap, disks, load and uptime (pending updates: see `packages`).
//!
//! Results use the Nagios plugin convention like plugins do: exit code (0 OK, 1 WARNING,
//! 2 CRITICAL, 3 UNKNOWN) and output whose first line may carry perfdata after `|`.

use std::collections::{BTreeMap, HashSet};

use sysinfo::{Disks, System};

use crate::{
    config::{Checks, Threshold, UptimeCheck},
    CheckResult,
};

pub struct Builtins {
    sys: System,
    disks: Disks,
}

fn status(value: f64, t: &Threshold) -> i32 {
    if value >= t.critical {
        2
    } else if value >= t.warning {
        1
    } else {
        0
    }
}

fn uptime_status(seconds: u64, t: &UptimeCheck) -> i32 {
    if seconds < t.critical * 60 {
        2
    } else if seconds < t.warning * 60 {
        1
    } else {
        0
    }
}

/// "12d 3h 4m", "3h 4m" or "4m".
fn duration(seconds: u64) -> String {
    let (d, h, m) = (seconds / 86400, seconds % 86400 / 3600, seconds % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h {m}m"),
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1024f64.powi(3)
}

fn percent(part: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 * 100.0 / total as f64
    }
}

/// Mount point patterns: exact match, or prefix match when ending in `*`.
fn excluded(mount: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => mount.starts_with(prefix),
        None => mount == p,
    })
}

impl Builtins {
    pub fn new() -> Self {
        let mut sys = System::new();
        // CPU usage is measured between two refreshes; this is the baseline.
        sys.refresh_cpu_usage();
        Self { sys, disks: Disks::new_with_refreshed_list() }
    }

    /// Runs every enabled built-in check whose name is not in `skip` (replaced by a plugin).
    pub fn run(&mut self, cfg: &Checks, interval: u64, skip: &HashSet<String>) -> Vec<CheckResult> {
        let mut out = Vec::new();
        let mut push = |name: &str, exit_code: i32, output: String| {
            if !skip.contains(name) {
                out.push(CheckResult { name: name.to_string(), exit_code, output, interval });
            }
        };

        if cfg.cpu.enabled {
            self.sys.refresh_cpu_usage();
            let usage = self.sys.global_cpu_usage() as f64;
            let cores = self.sys.cpus().len();
            push(
                "CPU",
                status(usage, &cfg.cpu),
                format!(
                    "CPU usage {usage:.1}% ({cores} cores) | usage={usage:.1}%;{};{};0;100",
                    cfg.cpu.warning, cfg.cpu.critical
                ),
            );
        }

        if cfg.memory.enabled || cfg.swap.enabled {
            self.sys.refresh_memory();
        }
        if cfg.memory.enabled {
            let (total, used) = (self.sys.total_memory(), self.sys.used_memory());
            let p = percent(used, total);
            push(
                "MEMORY",
                status(p, &cfg.memory),
                format!(
                    "Memory {p:.1}% used ({:.2} GiB of {:.2} GiB) | used={p:.1}%;{};{};0;100 used_bytes={used}B total_bytes={total}B",
                    gib(used),
                    gib(total),
                    cfg.memory.warning,
                    cfg.memory.critical
                ),
            );
        }
        if cfg.swap.enabled {
            let (total, used) = (self.sys.total_swap(), self.sys.used_swap());
            if total == 0 {
                push("SWAP", 0, "No swap configured".into());
            } else {
                let p = percent(used, total);
                push(
                    "SWAP",
                    status(p, &cfg.swap),
                    format!(
                        "Swap {p:.1}% used ({:.2} GiB of {:.2} GiB) | used={p:.1}%;{};{};0;100 used_bytes={used}B",
                        gib(used),
                        gib(total),
                        cfg.swap.warning,
                        cfg.swap.critical
                    ),
                );
            }
        }

        if cfg.disk.enabled {
            self.disks.refresh(true);
            // Bind mounts show the same file system several times: report it once, at its
            // shortest mount point.
            let mut by_device: BTreeMap<(String, u64), (String, u64, String)> = BTreeMap::new();
            for d in self.disks.list() {
                let mount = d.mount_point().to_string_lossy().into_owned();
                let fs = d.file_system().to_string_lossy().to_lowercase();
                if d.total_space() == 0 || excluded(&mount, &cfg.disk.exclude) || cfg.disk.exclude_fs.iter().any(|f| f.eq_ignore_ascii_case(&fs)) {
                    continue;
                }
                let key = (d.name().to_string_lossy().into_owned(), d.total_space());
                let entry = by_device.entry(key).or_insert_with(|| (mount.clone(), d.available_space(), fs));
                if mount.len() < entry.0.len() {
                    entry.0 = mount;
                }
            }
            let seen: BTreeMap<String, (u64, u64, String)> =
                by_device.into_iter().map(|((_, total), (mount, available, fs))| (mount, (total, available, fs))).collect();
            for (mount, (total, available, fs)) in seen {
                let used = total.saturating_sub(available);
                let p = percent(used, total);
                push(
                    &format!("DISK {mount}"),
                    status(p, &cfg.disk.as_threshold()),
                    format!(
                        "{mount} ({fs}) {p:.1}% used, {:.2} GiB of {:.2} GiB free | used={p:.1}%;{};{};0;100 free_bytes={available}B total_bytes={total}B",
                        gib(available),
                        gib(total),
                        cfg.disk.warning,
                        cfg.disk.critical
                    ),
                );
            }
        }

        #[cfg(unix)]
        if cfg.load.enabled {
            let load = System::load_average();
            let cores = self.sys.cpus().len().max(1) as f64;
            let per_core = load.one / cores;
            push(
                "LOAD",
                status(per_core, &cfg.load),
                format!(
                    "Load average {:.2}, {:.2}, {:.2} ({} cores) | load1={:.2};{};{} load5={:.2} load15={:.2}",
                    load.one,
                    load.five,
                    load.fifteen,
                    cores,
                    load.one,
                    cfg.load.warning * cores,
                    cfg.load.critical * cores,
                    load.five,
                    load.fifteen
                ),
            );
        }

        if cfg.uptime.enabled {
            let seconds = System::uptime();
            let since = if seconds < cfg.uptime.warning.max(cfg.uptime.critical) * 60 { " (recently rebooted)" } else { "" };
            push(
                "UPTIME",
                uptime_status(seconds, &cfg.uptime),
                format!("Up for {}{since} | uptime={seconds}s", duration(seconds)),
            );
        }
        out
    }
}

impl crate::config::DiskCheck {
    fn as_threshold(&self) -> Threshold {
        Threshold { enabled: self.enabled, warning: self.warning, critical: self.critical }
    }
}

/// Operating system description sent to the server.
pub fn os_description() -> String {
    System::long_os_version().or_else(System::name).unwrap_or_else(|| std::env::consts::OS.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_exclusion() {
        let p = vec!["/proc*".to_string(), "/boot/efi".to_string()];
        assert!(excluded("/proc/sys", &p));
        assert!(excluded("/boot/efi", &p));
        assert!(!excluded("/boot", &p));
    }

    #[test]
    fn thresholds() {
        let t = Threshold { enabled: true, warning: 80.0, critical: 90.0 };
        assert_eq!(status(50.0, &t), 0);
        assert_eq!(status(85.0, &t), 1);
        assert_eq!(status(95.0, &t), 2);
    }

    #[test]
    fn uptime() {
        let t = UptimeCheck { enabled: true, warning: 10, critical: 2 };
        assert_eq!(uptime_status(60, &t), 2);
        assert_eq!(uptime_status(300, &t), 1);
        assert_eq!(uptime_status(3600, &t), 0);
        assert_eq!(uptime_status(0, &UptimeCheck { enabled: true, warning: 0, critical: 0 }), 0);
        assert_eq!(duration(59), "0m");
        assert_eq!(duration(3 * 3600 + 240), "3h 4m");
        assert_eq!(duration(12 * 86400 + 3600 + 60), "12d 1h 1m");
    }
}
