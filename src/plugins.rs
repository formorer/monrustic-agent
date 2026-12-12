//! Plugins: scripts and programs in the plugin directory.
//!
//! Every file containing `PLUGIN_NAME=<NAME>` (usually in a comment, or as a string in a
//! compiled program) is a plugin. It is executed periodically and reported to the server as
//! the service `<NAME>`, following the Nagios plugin convention: exit code 0 OK, 1 WARNING,
//! 2 CRITICAL, everything else UNKNOWN; stdout (and stderr) is the message, optional perfdata
//! after `|` on the first line becomes metrics. Optional `PLUGIN_INTERVAL=<seconds>` and
//! `PLUGIN_TIMEOUT=<seconds>` override the defaults.
//!
//! Executable files run directly; other files run with an interpreter chosen by their
//! extension (`.py`, `.pl`, `.sh`, `.ps1`, `.bat`, ...).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime},
};

use tokio::process::Command;

use crate::{config::PluginConfig, CheckResult};

/// Plugins are read completely to find the marker; larger files are skipped.
const MAX_PLUGIN_SIZE: u64 = 64 * 1024 * 1024;
const MAX_OUTPUT: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Plugin {
    pub path: PathBuf,
    pub name: String,
    pub interval: Option<u64>,
    pub timeout: Option<u64>,
}

/// The value after `KEY=`, optionally quoted, at a word boundary.
fn marker<'a>(content: &'a [u8], key: &str) -> Option<&'a str> {
    let key = key.as_bytes();
    let mut from = 0;
    while let Some(pos) = content[from..].windows(key.len()).position(|w| w == key).map(|p| p + from) {
        from = pos + key.len();
        if pos > 0 && (content[pos - 1].is_ascii_alphanumeric() || content[pos - 1] == b'_') {
            continue;
        }
        let rest = &content[from..];
        // Quoted values may contain spaces: PLUGIN_NAME="System Packages".
        let quote = rest.first().copied().filter(|c| matches!(c, b'"' | b'\''));
        let rest = if quote.is_some() { &rest[1..] } else { rest };
        let len = rest
            .iter()
            .take_while(|&&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':' | b'/') || (c == b' ' && quote.is_some()))
            .count();
        let value = std::str::from_utf8(&rest[..len]).ok().map(str::trim_end);
        if let Some(value) = value.filter(|v| !v.is_empty() && v.len() <= 128) {
            return Some(value);
        }
    }
    None
}

pub fn parse(path: &Path, content: &[u8]) -> Option<Plugin> {
    let name = marker(content, "PLUGIN_NAME=")?;
    let number = |key| marker(content, key).and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0);
    Some(Plugin {
        path: path.to_path_buf(),
        name: name.to_string(),
        interval: number("PLUGIN_INTERVAL=").map(|v| v.clamp(10, 86400)),
        timeout: number("PLUGIN_TIMEOUT=").map(|v| v.clamp(1, 3600)),
    })
}

/// Unix: the file must belong to root or the agent's user and must not be writable by others.
#[cfg(unix)]
fn permission_problem(meta: &std::fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != 0 && meta.uid() != euid {
        return Some(format!("owned by uid {}, not root or the agent's user", meta.uid()));
    }
    if meta.mode() & 0o022 != 0 {
        return Some(format!("writable by group or others (mode {:o})", meta.mode() & 0o7777));
    }
    None
}

#[cfg(not(unix))]
fn permission_problem(_meta: &std::fs::Metadata) -> Option<String> {
    None
}

/// Finds plugins in the plugin directory; files are only re-read when they change.
#[derive(Default)]
pub struct Scanner {
    cache: HashMap<PathBuf, (SystemTime, u64, Option<Plugin>)>,
    warned: HashSet<String>,
}

impl Scanner {
    fn warn_once(&mut self, msg: String) {
        if self.warned.insert(msg.clone()) {
            tracing::warn!("{msg}");
        }
    }

    /// The plugins by name; a later file with an already used name is ignored.
    pub fn scan(&mut self, cfg: &PluginConfig) -> BTreeMap<String, Plugin> {
        let dir = &cfg.directory;
        let mut out = BTreeMap::new();
        if !cfg.enabled {
            return out;
        }
        if cfg.strict_permissions {
            if let Some(problem) = std::fs::metadata(dir).ok().and_then(|m| permission_problem(&m)) {
                self.warn_once(format!("plugin directory {} is {problem}; no plugins are run", dir.display()));
                return out;
            }
        }
        let mut paths: Vec<PathBuf> = match std::fs::read_dir(dir) {
            Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
            Err(e) => {
                self.warn_once(format!("plugin directory {}: {e}", dir.display()));
                return out;
            }
        };
        paths.sort();
        let mut present = HashSet::new();
        for path in paths {
            let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if file_name.starts_with('.') || file_name.ends_with('~') {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if !meta.is_file() {
                continue;
            }
            present.insert(path.clone());
            if cfg.strict_permissions {
                if let Some(problem) = permission_problem(&meta) {
                    self.warn_once(format!("plugin {} is {problem}; skipped", path.display()));
                    continue;
                }
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let plugin = match self.cache.get(&path) {
                Some((m, len, p)) if *m == modified && *len == meta.len() => p.clone(),
                _ => {
                    let p = if meta.len() > MAX_PLUGIN_SIZE {
                        None
                    } else {
                        std::fs::read(&path).ok().and_then(|c| parse(&path, &c))
                    };
                    match &p {
                        Some(p) => tracing::info!("found plugin {} in {}", p.name, path.display()),
                        None => tracing::debug!("{} has no PLUGIN_NAME, ignored", path.display()),
                    }
                    self.cache.insert(path.clone(), (modified, meta.len(), p.clone()));
                    p
                }
            };
            if let Some(p) = plugin {
                if let Some(first) = out.get(&p.name) {
                    let first: &Plugin = first;
                    self.warn_once(format!("plugin name {} is used by {} and {}; the latter is ignored", p.name, first.path.display(), p.path.display()));
                    continue;
                }
                out.insert(p.name.clone(), p);
            }
        }
        self.cache.retain(|p, _| present.contains(p));
        out
    }
}

/// Interpreter and its arguments for files that are not executable themselves.
fn interpreter(path: &Path) -> Option<(&'static str, &'static [&'static str])> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        #[cfg(windows)]
        "py" => ("python", &[]),
        #[cfg(not(windows))]
        "py" => ("python3", &[]),
        "pl" => ("perl", &[]),
        "sh" => ("sh", &[]),
        "bash" => ("bash", &[]),
        "rb" => ("ruby", &[]),
        "php" => ("php", &[]),
        "js" => ("node", &[]),
        "lua" => ("lua", &[]),
        "rs" => ("rust-script", &[]),
        #[cfg(windows)]
        "ps1" => ("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]),
        #[cfg(not(windows))]
        "ps1" => ("pwsh", &["-NoProfile", "-NonInteractive", "-File"]),
        "bat" | "cmd" => ("cmd.exe", &["/C"]),
        "vbs" => ("cscript.exe", &["//Nologo"]),
        _ => return None,
    })
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(windows)]
    {
        matches!(path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("exe" | "com"))
    }
}

fn command(path: &Path) -> Option<Command> {
    if is_executable(path) {
        return Some(Command::new(path));
    }
    let (program, args) = interpreter(path)?;
    let mut cmd = Command::new(program);
    cmd.args(args).arg(path);
    Some(cmd)
}

pub fn truncate(mut s: String) -> String {
    if s.len() > MAX_OUTPUT {
        let mut end = MAX_OUTPUT;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("...");
    }
    s
}

/// Runs a command without input and returns its output, or `None` when it was killed after
/// `timeout` (on Linux/BSD together with its child processes).
pub async fn exec(mut cmd: Command, timeout: Duration) -> std::io::Result<Option<std::process::Output>> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // Own process group, so a timeout also ends the command's child processes.
    #[cfg(unix)]
    cmd.process_group(0);
    let child = cmd.spawn()?;
    #[cfg(unix)]
    let pid = child.id();
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(output) => output.map(Some),
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = pid {
                unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
            }
            Ok(None)
        }
    }
}

/// stdout, followed by stderr, trimmed.
pub fn combined_output(o: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
    match (stdout.is_empty(), stderr.is_empty()) {
        (_, true) => stdout,
        (true, false) => stderr,
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

/// Executes a plugin and returns its result.
pub async fn run(plugin: &Plugin, cfg: &PluginConfig, hostname: &str, interval: u64) -> CheckResult {
    let timeout = Duration::from_secs(plugin.timeout.unwrap_or(cfg.timeout));
    let result = |exit_code, output: String| CheckResult { name: plugin.name.clone(), exit_code, output: truncate(output), interval };
    let Some(mut cmd) = command(&plugin.path) else {
        return result(3, format!("{} is not executable and has no known extension", plugin.path.display()));
    };
    cmd.current_dir(&cfg.directory).env("MONRUSTIC_HOSTNAME", hostname).env("MONRUSTIC_PLUGIN_NAME", &plugin.name);
    let started = Instant::now();
    match exec(cmd, timeout).await {
        Ok(Some(o)) => {
            let code = o.status.code().unwrap_or(3);
            tracing::debug!("plugin {} exited with {code} after {:?}", plugin.name, started.elapsed());
            result(code, combined_output(&o))
        }
        Ok(None) => result(2, format!("plugin timed out after {}s", timeout.as_secs())),
        Err(e) => result(3, format!("cannot execute {}: {e}", plugin.path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        let p = parse(Path::new("x"), b"#!/bin/sh\n# PLUGIN_NAME=MEMORY\n# PLUGIN_INTERVAL=300\necho ok").unwrap();
        assert_eq!(p.name, "MEMORY");
        assert_eq!(p.interval, Some(300));
        assert_eq!(p.timeout, None);
        let p = parse(Path::new("x"), b"name = \"PLUGIN_NAME='Quoted_1'\"").unwrap();
        assert_eq!(p.name, "Quoted_1");
        let p = parse(Path::new("x"), b"# PLUGIN_NAME=\"System Packages\"\n").unwrap();
        assert_eq!(p.name, "System Packages");
        let p = parse(Path::new("x"), b"# PLUGIN_NAME='DISK /var' ok\n").unwrap();
        assert_eq!(p.name, "DISK /var");
        let p = parse(Path::new("x"), b"# PLUGIN_NAME=System Packages\n").unwrap();
        assert_eq!(p.name, "System");
        assert!(parse(Path::new("x"), b"MY_PLUGIN_NAME=NOPE").is_none());
        assert!(parse(Path::new("x"), b"\0\x7fELF...PLUGIN_NAME=RUST_CHECK\0...").is_some_and(|p| p.name == "RUST_CHECK"));
    }

    #[test]
    fn interpreters() {
        assert_eq!(interpreter(Path::new("a.PL")).unwrap().0, "perl");
        assert!(interpreter(Path::new("a.txt")).is_none());
    }
}
