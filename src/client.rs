//! Check scheduling and the connection to the server.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::{net::TcpStream, sync::Notify, time::Instant};

use crate::{builtin, config::Config, noise::Channel, packages, plugins, CheckResult};

pub const DEFAULT_PORT: u16 = 7071;

/// Results not yet delivered to the server; only the newest result per check is kept.
#[derive(Default)]
pub struct Pending {
    results: Mutex<BTreeMap<String, CheckResult>>,
    notify: Notify,
}

impl Pending {
    fn push(&self, r: CheckResult) {
        self.results.lock().unwrap_or_else(|e| e.into_inner()).insert(r.name.clone(), r);
        self.notify.notify_one();
    }

    fn take(&self) -> Vec<CheckResult> {
        std::mem::take(&mut *self.results.lock().unwrap_or_else(|e| e.into_inner())).into_values().collect()
    }

    /// Puts back results that could not be delivered, unless newer ones arrived meanwhile.
    fn restore(&self, results: Vec<CheckResult>) {
        let mut pending = self.results.lock().unwrap_or_else(|e| e.into_inner());
        for r in results {
            pending.entry(r.name.clone()).or_insert(r);
        }
    }
}

/// Runs the built-in checks and plugins on their intervals.
pub async fn schedule(cfg: Arc<Config>, hostname: String, pending: Arc<Pending>) {
    let mut builtins = builtin::Builtins::new();
    let mut scanner = plugins::Scanner::default();
    let mut found = BTreeMap::new();
    let mut next_scan = Instant::now();
    let mut next_builtin = Instant::now() + Duration::from_secs(2);
    let mut next_plugin: HashMap<String, Instant> = HashMap::new();
    let running: Arc<Mutex<HashSet<String>>> = Arc::default();
    // Package managers are slow: the first check runs a little after the start, in the background.
    let check_packages = cfg.checks.system_packages.enabled && packages::supported();
    if cfg.checks.system_packages.enabled && !check_packages {
        tracing::info!("no supported package manager found; {} is not reported", packages::NAME);
    }
    let mut next_packages = Instant::now() + Duration::from_secs(30);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tick.tick().await;
        let now = Instant::now();
        if now >= next_scan {
            found = scanner.scan(&cfg.plugins);
            next_plugin.retain(|name, _| found.contains_key(name));
            next_scan = now + Duration::from_secs(15);
        }
        if now >= next_builtin {
            // A plugin named like a built-in check (e.g. MEMORY) replaces it.
            let skip: HashSet<String> = found.keys().cloned().collect();
            for r in builtins.run(&cfg.checks, cfg.interval, &skip) {
                pending.push(r);
            }
            next_builtin = now + Duration::from_secs(cfg.interval);
        }
        if check_packages && now >= next_packages && !found.contains_key(packages::NAME) {
            let check = &cfg.checks.system_packages;
            next_packages = now + Duration::from_secs(check.interval);
            if running.lock().unwrap_or_else(|e| e.into_inner()).insert(packages::NAME.to_string()) {
                let (check, pending, running) = (check.clone(), pending.clone(), running.clone());
                tokio::spawn(async move {
                    if let Some(r) = packages::run(&check).await {
                        pending.push(r);
                    }
                    running.lock().unwrap_or_else(|e| e.into_inner()).remove(packages::NAME);
                });
            }
        }
        for (name, plugin) in &found {
            let due = next_plugin.get(name).is_none_or(|t| now >= *t);
            if !due || !running.lock().unwrap_or_else(|e| e.into_inner()).insert(name.clone()) {
                continue;
            }
            let interval = plugin.interval.unwrap_or(cfg.interval);
            next_plugin.insert(name.clone(), now + Duration::from_secs(interval));
            let (plugin, cfg, hostname, pending, running) =
                (plugin.clone(), cfg.clone(), hostname.clone(), pending.clone(), running.clone());
            tokio::spawn(async move {
                let r = plugins::run(&plugin, &cfg.plugins, &hostname, interval).await;
                tracing::debug!("plugin {} -> {} {}", plugin.name, r.exit_code, r.output.lines().next().unwrap_or(""));
                pending.push(r);
                running.lock().unwrap_or_else(|e| e.into_inner()).remove(&plugin.name);
            });
        }
    }
}

#[derive(Serialize)]
struct Hello<'a> {
    hostname: &'a str,
    version: &'a str,
    os: &'a str,
    interval: u64,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AgentMessage<'a> {
    Report { results: &'a [CheckResult] },
    Ping,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMessage {
    Welcome { host: String },
    Ack { accepted: usize },
    Error { message: String },
}

/// Resolves "host:port", "[v6]:port", a bare address or a bare hostname (default port).
async fn resolve(server: &str) -> Result<Vec<SocketAddr>> {
    let server = server.trim();
    if let Ok(a) = server.parse::<SocketAddr>() {
        return Ok(vec![a]);
    }
    if let Ok(ip) = server.trim_matches(|c| c == '[' || c == ']').parse::<std::net::IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, DEFAULT_PORT)]);
    }
    let target = if server.contains(':') { server.to_string() } else { format!("{server}:{DEFAULT_PORT}") };
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(&target).await.with_context(|| format!("resolving {target}"))?.collect();
    if addrs.is_empty() {
        bail!("{target} has no addresses");
    }
    Ok(addrs)
}

async fn connect(server: &str) -> Result<TcpStream> {
    let mut last = None;
    for addr in resolve(server).await? {
        match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = Some(anyhow::anyhow!("connecting to {addr}: {e}")),
            Err(_) => last = Some(anyhow::anyhow!("connecting to {addr}: timed out")),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no address to connect to")))
}

/// Why a session ended.
enum End {
    /// Connection problem: reconnect with backoff.
    Failed(anyhow::Error),
    /// The server refused this agent: retry slowly.
    Refused(String),
}

async fn session(cfg: &Config, hostname: &str, pending: &Pending, connected: &mut bool) -> End {
    let stream = match connect(&cfg.server).await {
        Ok(s) => s,
        Err(e) => return End::Failed(e),
    };
    let os = builtin::os_description();
    let hello = Hello { hostname, version: env!("CARGO_PKG_VERSION"), os: &os, interval: cfg.interval };
    let mut ch = match Channel::connect(stream, &cfg.private_key, &cfg.server_public_key, &hello).await {
        Ok(c) => c,
        Err(e) => return End::Failed(e),
    };
    match tokio::time::timeout(Duration::from_secs(15), ch.recv::<ServerMessage>()).await {
        Ok(Ok(ServerMessage::Welcome { host })) => {
            tracing::info!("connected to {} as host '{host}'", cfg.server);
            *connected = true;
        }
        Ok(Ok(ServerMessage::Error { message })) => return End::Refused(message),
        Ok(Ok(ServerMessage::Ack { .. })) => return End::Failed(anyhow::anyhow!("unexpected reply from the server")),
        Ok(Err(e)) => return End::Failed(e),
        Err(_) => return End::Failed(anyhow::anyhow!("no welcome from the server")),
    }

    let heartbeat = Duration::from_secs(cfg.interval);
    loop {
        // Report as soon as results are pending, or ping once per interval.
        if tokio::time::timeout(heartbeat, pending.notify.notified()).await.is_ok() {
            // Results of one round usually arrive together; send them in one report.
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let batch = pending.take();
        let msg = if batch.is_empty() { AgentMessage::Ping } else { AgentMessage::Report { results: &batch } };
        let reply = async {
            ch.send(&msg).await?;
            tokio::time::timeout(Duration::from_secs(30), ch.recv::<ServerMessage>()).await.context("no reply from the server")?
        };
        match reply.await {
            Ok(ServerMessage::Ack { accepted }) => tracing::debug!("server accepted {accepted} of {} results", batch.len()),
            Ok(ServerMessage::Error { message }) => {
                pending.restore(batch);
                return End::Refused(message);
            }
            Ok(ServerMessage::Welcome { .. }) => {}
            Err(e) => {
                pending.restore(batch);
                return End::Failed(e);
            }
        }
    }
}

/// Keeps a connection to the server, reconnecting with exponential backoff.
pub async fn connection(cfg: Arc<Config>, hostname: String, pending: Arc<Pending>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let mut connected = false;
        let end = session(&cfg, &hostname, &pending, &mut connected).await;
        if connected {
            backoff = Duration::from_secs(1);
        }
        match end {
            End::Failed(e) => {
                tracing::warn!("server {}: {e:#}; retrying in {}s", cfg.server, backoff.as_secs());
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(300));
            }
            // Refusals end once an admin changes the host or settings: retry at a steady pace.
            End::Refused(reason) => {
                tracing::error!("server {} refused host '{hostname}': {reason}; retrying in 60s", cfg.server);
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn server_addresses() {
        assert_eq!(resolve("192.0.2.1").await.unwrap()[0].to_string(), "192.0.2.1:7071");
        assert_eq!(resolve("192.0.2.1:9000").await.unwrap()[0].to_string(), "192.0.2.1:9000");
        assert_eq!(resolve("2001:db8::1").await.unwrap()[0].to_string(), "[2001:db8::1]:7071");
        assert_eq!(resolve("[2001:db8::1]:9000").await.unwrap()[0].to_string(), "[2001:db8::1]:9000");
        assert_eq!(resolve("localhost").await.unwrap()[0].port(), 7071);
    }

    #[test]
    fn pending_keeps_newest() {
        let p = Pending::default();
        let r = |code| CheckResult { name: "X".into(), exit_code: code, output: String::new(), interval: 60 };
        p.push(r(0));
        let batch = p.take();
        p.push(r(2));
        p.restore(batch);
        assert_eq!(p.take()[0].exit_code, 2);
    }
}
