mod builtin;
mod client;
mod config;
mod noise;
mod plugins;
mod packages;
#[cfg(windows)]
mod windows;

use std::{collections::HashSet, path::PathBuf, sync::Arc};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde::Serialize;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

/// Result of a built-in check or plugin, in the Nagios plugin convention.
#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub name: String,
    /// 0 OK, 1 WARNING, 2 CRITICAL, everything else UNKNOWN.
    pub exit_code: i32,
    pub output: String,
    /// Seconds between two executions; lets the server detect missing results.
    pub interval: u64,
}

#[derive(Parser)]
#[command(name = "monrustic-agent", version, about = "Monrustic monitoring agent")]
struct Cli {
    /// Path to the YAML configuration file.
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Connect to the server and report results (default).
    Run,
    /// Run all checks and plugins once and print their results, without contacting the server.
    Check,
    /// Generate a new keypair. Enter the public key at the host on the server.
    Genkey,
    /// Print the public key of the configured private key.
    Pubkey,
    /// Manage the Windows service.
    #[cfg(windows)]
    Service {
        #[command(subcommand)]
        action: windows::ServiceAction,
    },
}

pub fn init_logging(level: &str, writer: Option<std::fs::File>) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let _ = match writer {
        Some(file) => builder.with_ansi(false).with_writer(std::sync::Mutex::new(file)).try_init(),
        None => builder.with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr())).with_writer(std::io::stderr).try_init(),
    };
}

/// Validates the connection settings of a loaded configuration.
fn connection_config(path: &std::path::Path) -> Result<Config> {
    let cfg = Config::load(path)?;
    if cfg.server.trim().is_empty() || cfg.private_key.trim().is_empty() || cfg.server_public_key.trim().is_empty() {
        bail!("{}: 'server', 'server_public_key' and 'private_key' must be set", path.display());
    }
    noise::decode_key(&cfg.private_key).context("'private_key'")?;
    noise::decode_key(&cfg.server_public_key).context("'server_public_key'")?;
    if cfg.hostname().is_empty() {
        bail!("the hostname cannot be determined; set 'hostname'");
    }
    Ok(cfg)
}

/// Runs the agent until the future is dropped.
pub async fn agent(cfg: Config) -> Result<()> {
    let cfg = Arc::new(cfg);
    let hostname = cfg.hostname();
    tracing::info!(
        "Monrustic agent {} starting as host '{hostname}', server {}, plugins in {}",
        env!("CARGO_PKG_VERSION"),
        cfg.server,
        cfg.plugins.directory.display()
    );
    #[cfg(unix)]
    if unsafe { libc::geteuid() } == 0 {
        tracing::warn!("running as root; run the agent as the unprivileged user 'monrustic-agent' instead");
    }
    let pending = Arc::new(client::Pending::default());
    tokio::spawn(client::schedule(cfg.clone(), hostname.clone(), pending.clone()));
    client::connection(cfg, hostname, pending).await;
    Ok(())
}

async fn check_once(cfg: Config) -> Result<()> {
    let hostname = cfg.hostname();
    let mut builtins = builtin::Builtins::new();
    let found = plugins::Scanner::default().scan(&cfg.plugins);
    // CPU usage needs a measurement period.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let skip: HashSet<String> = found.keys().cloned().collect();
    let mut results = builtins.run(&cfg.checks, cfg.interval, &skip);
    if cfg.checks.system_packages.enabled && !skip.contains(packages::NAME) {
        results.extend(packages::run(&cfg.checks.system_packages).await);
    }
    for p in found.values() {
        results.push(plugins::run(p, &cfg.plugins, &hostname, p.interval.unwrap_or(cfg.interval)).await);
    }
    println!("host: {hostname}");
    for r in results {
        let state = match r.exit_code {
            0 => "OK",
            1 => "WARNING",
            2 => "CRITICAL",
            _ => "UNKNOWN",
        };
        println!("{:<20} {:<8} {}", r.name, state, r.output.replace('\n', "\n                              "));
    }
    Ok(())
}

async fn wait_for_shutdown() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = cli.config.clone().unwrap_or_else(config::default_config_path);
    let runtime = || tokio::runtime::Builder::new_multi_thread().enable_all().build();
    match cli.command.unwrap_or(Cmd::Run) {
        Cmd::Genkey => {
            let (private, public) = noise::generate_keypair()?;
            println!("private_key: {private}\npublic_key:  {public}");
            Ok(())
        }
        Cmd::Pubkey => {
            let cfg = Config::load(&path)?;
            println!("{}", noise::public_key(&cfg.private_key).context("'private_key'")?);
            Ok(())
        }
        Cmd::Check => {
            // Works without connection settings, to try out plugins.
            let cfg = if path.exists() { Config::load(&path)? } else { Config::default() };
            init_logging(&cfg.logging.level, None);
            runtime()?.block_on(check_once(cfg))
        }
        Cmd::Run => {
            let cfg = connection_config(&path)?;
            init_logging(&cfg.logging.level, None);
            runtime()?.block_on(async {
                tokio::select! {
                    r = agent(cfg) => r,
                    r = wait_for_shutdown() => {
                        tracing::info!("shutting down");
                        r
                    }
                }
            })
        }
        #[cfg(windows)]
        Cmd::Service { action } => windows::service(action, &path),
    }
}
