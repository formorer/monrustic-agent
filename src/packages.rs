//! Built-in check "System Packages": pending package updates from the configured repositories.
//!
//! * Debian, Ubuntu: `apt-get -s dist-upgrade` (simulation; uses the package lists that
//!   apt-daily.timer refreshes)
//! * RHEL, Rocky, AlmaLinux, Fedora: `yum check-update`, or `dnf` when yum is missing (as a
//!   normal user, they keep their own metadata cache in /var/tmp)
//! * FreeBSD: `pkg version` against the repository catalogue; `pkg audit` for vulnerable packages
//! * Windows: Windows Update (Windows Update Agent API, honours WSUS)
//!
//! Everything runs as the agent's unprivileged user; nothing is installed or refreshed as root.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::process::Command;

use crate::{
    config::PackagesCheck,
    plugins::{combined_output, exec, truncate},
    CheckResult,
};

pub const NAME: &str = "System Packages";
/// Packages listed per category in the message.
const MAX_LISTED: usize = 50;

// Each platform constructs only some of the variants.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Manager {
    Apt,
    Yum,
    Dnf,
    Pkg,
    WindowsUpdate,
}

impl Manager {
    fn label(self) -> &'static str {
        match self {
            Manager::Apt => "apt",
            Manager::Yum => "yum",
            Manager::Dnf => "dnf",
            Manager::Pkg => "pkg",
            Manager::WindowsUpdate => "Windows Update",
        }
    }
}

/// Pending updates by name; `security` is `None` when it cannot be determined.
#[derive(Debug, Default, PartialEq)]
struct Updates {
    all: Vec<String>,
    security: Option<Vec<String>>,
}

#[cfg(not(any(windows, target_os = "freebsd", target_os = "dragonfly")))]
fn find_program(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin", "/usr/local/sbin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The package manager of this system, if supported.
fn detect() -> Option<(Manager, PathBuf)> {
    #[cfg(windows)]
    return Some((Manager::WindowsUpdate, PathBuf::from("powershell.exe")));
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly"))]
    {
        // /usr/sbin/pkg is only the bootstrapper; pkg itself lives in /usr/local/sbin.
        let pkg = Path::new("/usr/local/sbin/pkg");
        return pkg.is_file().then(|| (Manager::Pkg, pkg.to_path_buf()));
    }
    #[cfg(not(any(windows, target_os = "freebsd", target_os = "dragonfly")))]
    {
        [("apt-get", Manager::Apt), ("yum", Manager::Yum), ("dnf", Manager::Dnf)]
            .into_iter()
            .find_map(|(name, m)| find_program(name).map(|p| (m, p)))
    }
}

/// Whether this system has a supported package manager (otherwise the check is not reported).
pub fn supported() -> bool {
    detect().is_some()
}

/// `Inst <name> [<old>] (<new> <origin>:<version>/<suite> [<arch>])` lines of an apt simulation.
fn parse_apt(out: &str) -> Updates {
    let mut u = Updates { security: Some(Vec::new()), ..Default::default() };
    for line in out.lines() {
        let Some(rest) = line.strip_prefix("Inst ") else { continue };
        let Some(name) = rest.split_whitespace().next() else { continue };
        u.all.push(name.to_string());
        // Origins of the new version, e.g. "Debian-Security:13/stable-security" or
        // "Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security".
        let origins = rest.split_once('(').map_or("", |(_, s)| s.split('[').next().unwrap_or(""));
        if origins.contains("-security") {
            u.security.get_or_insert_with(Vec::new).push(name.to_string());
        }
    }
    u
}

/// Packages of `yum/dnf check-update`: `<name>.<arch>  <version>  <repo>`; long names wrap the
/// rest onto the next, indented line. The "Obsoleting Packages" section is not counted.
fn parse_rpm(out: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in out.lines() {
        if line.starts_with("Obsoleting") {
            break;
        }
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if matches!(fields.len(), 1 | 3) && fields[0].contains('.') && !fields[0].ends_with(':') {
            let name = fields[0].rsplit_once('.').map_or(fields[0], |(n, _)| n);
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Package names (`<name>-<version>`, optionally followed by more columns), one per line.
fn parse_pkg(out: &str) -> Vec<String> {
    out.lines().filter_map(|l| l.split_whitespace().next()).map(str::to_string).collect()
}

/// `<1 if security, else 0>\t<title>` lines written by the Windows Update script.
fn parse_windows(out: &str) -> Updates {
    let mut u = Updates { security: Some(Vec::new()), ..Default::default() };
    for line in out.lines() {
        let Some((sec, title)) = line.trim_end_matches('\r').split_once('\t') else { continue };
        u.all.push(title.to_string());
        if sec == "1" {
            u.security.get_or_insert_with(Vec::new).push(title.to_string());
        }
    }
    u
}

/// Lists pending updates of Windows Update. Security updates: category "Security Updates" (by
/// its ID, so it works in every language) or an MSRC severity.
const WINDOWS_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$searcher = (New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher()
$result = $searcher.Search("IsInstalled=0 and IsHidden=0 and Type='Software'")
foreach ($u in $result.Updates) {
  $sec = [bool]$u.MsrcSeverity -or [bool]($u.Categories | Where-Object { $_.CategoryID -eq '0fa1201d-4330-4fa8-8ae9-b877473b6441' })
  "{0}`t{1}" -f [int]$sec, $u.Title
}"#;

type Outcome = Result<Updates, String>;

async fn run_cmd(program: &Path, args: &[&str], timeout: Duration) -> Result<(i32, String, String), String> {
    let mut cmd = Command::new(program);
    cmd.args(args).env("LC_ALL", "C");
    match exec(cmd, timeout).await {
        Ok(Some(o)) => Ok((
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            combined_output(&o),
        )),
        Ok(None) => Err(format!("{} timed out after {}s", program.display(), timeout.as_secs())),
        Err(e) => Err(format!("cannot execute {}: {e}", program.display())),
    }
}

async fn query(manager: Manager, program: &Path, timeout: Duration) -> Outcome {
    let failed = |output: String| format!("{} failed: {}", manager.label(), output.lines().take(5).collect::<Vec<_>>().join(" "));
    match manager {
        Manager::Apt => {
            let (code, stdout, all) = run_cmd(program, &["-s", "-o", "Debug::NoLocking=1", "dist-upgrade"], timeout).await?;
            if code != 0 {
                return Err(failed(all));
            }
            Ok(parse_apt(&stdout))
        }
        Manager::Yum | Manager::Dnf => {
            // Exit code 100: updates available, 0: none.
            let (code, stdout, all) = run_cmd(program, &["-q", "check-update"], timeout).await?;
            if code != 0 && code != 100 {
                return Err(failed(all));
            }
            let all_names = parse_rpm(&stdout);
            // Without updateinfo metadata (or the yum security plugin) this fails: unknown.
            let security = match run_cmd(program, &["-q", "check-update", "--security"], timeout).await {
                Ok((0 | 100, out, _)) => Some(parse_rpm(&out)),
                _ => None,
            };
            Ok(Updates { all: all_names, security })
        }
        Manager::Pkg => {
            // -U: do not update the catalogue (needs root); -R: compare with the repositories.
            let (code, stdout, all) = run_cmd(program, &["version", "-qRUl", "<"], timeout).await?;
            if code != 0 {
                return Err(failed(all));
            }
            // Installed packages with known vulnerabilities; unknown without the vulnerability
            // database (fetched by the daily periodic security run).
            let security = match run_cmd(program, &["audit", "-q"], timeout).await {
                Ok((0, _, _)) => Some(Vec::new()),
                Ok((1, out, _)) if !out.trim().is_empty() => Some(parse_pkg(&out)),
                _ => None,
            };
            Ok(Updates { all: parse_pkg(&stdout), security })
        }
        Manager::WindowsUpdate => {
            let args = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", WINDOWS_SCRIPT];
            let (code, stdout, all) = run_cmd(program, &args, timeout).await?;
            if code != 0 {
                return Err(failed(all));
            }
            Ok(parse_windows(&stdout))
        }
    }
}

fn status(u: &Updates, cfg: &PackagesCheck) -> i32 {
    let total = u.all.len() as u64;
    let security = u.security.as_ref().map_or(0, Vec::len);
    if (cfg.security_critical && security > 0) || (cfg.critical > 0 && total >= cfg.critical) {
        2
    } else if cfg.warning > 0 && total >= cfg.warning {
        1
    } else {
        0
    }
}

fn listed(names: &[String]) -> String {
    let mut s = names.iter().take(MAX_LISTED).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > MAX_LISTED {
        s.push_str(&format!(" and {} more", names.len() - MAX_LISTED));
    }
    s
}

fn message(manager: Manager, u: &Updates, cfg: &PackagesCheck) -> String {
    let total = u.all.len();
    // pkg reports vulnerable installed packages rather than security updates.
    let (sec_word, sec_label) = if manager == Manager::Pkg { ("vulnerable", "Vulnerable") } else { ("security", "Security") };
    let crit = if cfg.critical > 0 { cfg.critical.to_string() } else { String::new() };
    let mut perf = format!("updates={total};{};{crit};0", if cfg.warning > 0 { cfg.warning.to_string() } else { String::new() });
    let mut summary = match total {
        0 => "System is up to date".to_string(),
        1 => "1 update available".to_string(),
        n => format!("{n} updates available"),
    };
    if let Some(sec) = &u.security {
        perf.push_str(&format!(" {sec_word}={};;{};0", sec.len(), if cfg.security_critical { "1" } else { "" }));
        if !sec.is_empty() {
            summary.push_str(&format!(", {} {sec_word}", sec.len()));
        }
    }
    let mut out = format!("{summary} ({}) | {perf}", manager.label());
    let security = u.security.as_deref().unwrap_or(&[]);
    if !security.is_empty() {
        out.push_str(&format!("\n{sec_label}: {}", listed(security)));
    }
    let other: Vec<String> = u.all.iter().filter(|n| !security.contains(n)).cloned().collect();
    if !other.is_empty() {
        out.push_str(&format!("\n{}: {}", if security.is_empty() { "Updates" } else { "Other" }, listed(&other)));
    }
    out
}

/// Runs the check; `None` when the system has no supported package manager.
pub async fn run(cfg: &PackagesCheck) -> Option<CheckResult> {
    let (manager, program) = detect()?;
    let started = std::time::Instant::now();
    let outcome = query(manager, &program, Duration::from_secs(cfg.timeout)).await;
    let (exit_code, output) = match outcome {
        Ok(u) => {
            tracing::debug!("{NAME}: {} updates via {} in {:?}", u.all.len(), manager.label(), started.elapsed());
            (status(&u, cfg), message(manager, &u, cfg))
        }
        Err(e) => (3, e),
    };
    Some(CheckResult { name: NAME.to_string(), exit_code, output: truncate(output), interval: cfg.interval })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PackagesCheck {
        PackagesCheck::default()
    }

    #[test]
    fn apt() {
        let out = "NOTE: This is only a simulation!\n\
            Inst passwd [1:4.17.4-2] (1:4.17.4-2+deb13u1 Debian-Security:13/stable-security [amd64])\n\
            Inst libssl3 [3.0.1] (3.0.2 Ubuntu:24.04/noble-security [amd64]) []\n\
            Inst zlib1g [1:1.3] (1:1.3.1 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])\n\
            Inst curl [8.14.1-2] (8.14.1-2+deb13u1 Debian:13.3/stable [amd64])\n\
            Conf passwd (1:4.17.4-2+deb13u1 Debian-Security:13/stable-security [amd64])\n";
        let u = parse_apt(out);
        assert_eq!(u.all, ["passwd", "libssl3", "zlib1g", "curl"]);
        assert_eq!(u.security.as_deref().unwrap(), ["passwd", "libssl3", "zlib1g"]);
        assert_eq!(status(&u, &cfg()), 2);
        assert_eq!(parse_apt("0 upgraded, 0 newly installed\n"), Updates { all: vec![], security: Some(vec![]) });
    }

    #[test]
    fn rpm() {
        let out = "\nacl.x86_64                2.4.0-1.el8_10         baseos\n\
            a-very-long-package-name-that-wraps.noarch\n                          1.2-3.el9              appstream\n\
            kernel.x86_64             5.14.0-570             baseos\n\
            kernel.aarch64            5.14.0-570             baseos\n\
            Obsoleting Packages\n\
            grub2-tools.x86_64        1:2.06-80.el9          baseos\n";
        assert_eq!(parse_rpm(out), ["acl", "a-very-long-package-name-that-wraps", "kernel"]);
        assert!(parse_rpm("").is_empty());
    }

    #[test]
    fn pkg_and_windows() {
        assert_eq!(parse_pkg("curl-8.11.0\nsudo-1.9.16   <\n\n"), ["curl-8.11.0", "sudo-1.9.16"]);
        let u = parse_windows("1\t2026-12 Cumulative Update (KB5050000)\r\n0\tDefender definitions\r\n");
        assert_eq!(u.all.len(), 2);
        assert_eq!(u.security.as_deref().unwrap(), ["2026-12 Cumulative Update (KB5050000)"]);
    }

    #[test]
    fn states_and_message() {
        let none = Updates { all: vec![], security: Some(vec![]) };
        assert_eq!(status(&none, &cfg()), 0);
        assert_eq!(message(Manager::Apt, &none, &cfg()), "System is up to date (apt) | updates=0;1;;0 security=0;;1;0");
        let some = Updates { all: vec!["a".into(), "b".into()], security: None };
        assert_eq!(status(&some, &cfg()), 1);
        assert_eq!(message(Manager::Dnf, &some, &cfg()), "2 updates available (dnf) | updates=2;1;;0\nUpdates: a, b");
        let sec = Updates { all: vec!["a".into(), "b".into()], security: Some(vec!["b".into()]) };
        assert_eq!(message(Manager::Apt, &sec, &cfg()), "2 updates available, 1 security (apt) | updates=2;1;;0 security=1;;1;0\nSecurity: b\nOther: a");
        let relaxed = PackagesCheck { security_critical: false, warning: 0, ..cfg() };
        assert_eq!(status(&sec, &relaxed), 0);
        let limit = PackagesCheck { critical: 2, ..relaxed };
        assert_eq!(status(&sec, &limit), 2);
    }
}
