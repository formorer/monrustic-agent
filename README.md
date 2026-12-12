# Monrustic Agent

The agent of [Monrustic](https://monrustic.com), a monitoring system written in Rust. It runs on
hosts using **active** monitoring and reports their state to the Monrustic server: CPU, memory,
swap, disks, load and uptime, plus the results of your own plugins in any language.

Supported platforms: **Linux**, **FreeBSD / OpenBSD / NetBSD / DragonFly BSD** and **Windows**.

## How it works

* The agent connects to the server (TCP port **7071**) and authenticates like WireGuard does, with
  the [Noise protocol framework](https://noiseprotocol.org/): `Noise_IK_25519_ChaChaPoly_BLAKE2s`
  (Curve25519, ChaCha20-Poly1305, BLAKE2s). It knows the server's public key; the server knows the
  agent's public key per host.
* The agent sends its hostname, encrypted, in the first handshake message. The server only answers
  when a host with that name exists in Monrustic **and** has this agent's public key. Results are
  accepted only while the host is set to *active* monitoring, is enabled and agents are allowed.
* Every result becomes a service of the host, created on the server when it is first reported. The
  server's `AGENT` service shows the connection and turns CRITICAL when the agent stops reporting.
* Results that cannot be delivered are kept (newest per check) and sent after reconnecting.

## Installation from packages

Every [release](https://github.com/gyptazy/monrustic-agent/releases) provides packages for x86_64
and aarch64, a tarball with the binary and a Windows `.zip`. The Linux binaries need glibc 2.28 or
newer: Debian 10+, Ubuntu 20.04+, RHEL / Rocky / AlmaLinux 8+.

```sh
apt install ./monrustic-agent_0.2.0-1_amd64.deb        # Debian, Ubuntu
dnf install ./monrustic-agent-0.2.0-1.x86_64.rpm       # RHEL, Rocky, AlmaLinux, Fedora
```

The packages create the user `monrustic-agent` and install:

| Path | Content |
|---|---|
| `/usr/bin/monrustic-agent` | the agent |
| `/etc/monrustic/agent.yaml` | configuration (`root:monrustic-agent`, mode 0640; kept on upgrades) |
| `/var/lib/monrustic/plugins/` | your plugins |
| `/usr/lib/systemd/system/monrustic-agent.service` | systemd unit |
| `/usr/share/doc/monrustic-agent/examples/plugins/` | example plugins |

Enter the configuration from the web interface into `/etc/monrustic/agent.yaml`, then
`systemctl enable --now monrustic-agent`. Upgrades restart a running agent.

## Building

```sh
cargo build --release
```

The binary is `target/release/monrustic-agent` (`.exe` on Windows). Packages are built with
[cargo-deb](https://github.com/kornelski/cargo-deb) and
[cargo-generate-rpm](https://github.com/cat-in-136/cargo-generate-rpm) (`cargo deb`,
`cargo generate-rpm`); see [`.github/workflows/build.yml`](.github/workflows/build.yml).

### Releases

The GitHub workflow tests and builds every push and pull request. Pushing a tag like `v0.2.0`
builds that version (the version in `Cargo.toml` is set from the tag), installs the packages on
Debian 12/13, Ubuntu 22.04/24.04, Rocky Linux 8/9 and AlmaLinux 10, and uploads the packages,
tarballs, the Windows `.zip` and `SHA256SUMS` to the GitHub release of the tag (created if it does
not exist yet):

```sh
git tag v0.2.0 && git push origin v0.2.0
```

## Setup

1. In the Monrustic web interface, create the host with **Active** monitoring. Its name must match
   the agent's `hostname` (by default the system hostname; case does not matter).
2. On the host's page, click **Generate key pair**. Monrustic shows a ready configuration with the
   server address, the server's public key, the hostname and the agent's private key. The private
   key is shown only once.

   Alternatively generate the keypair on the host, so the private key never leaves it, and click
   **Use agent's public key**:

   ```sh
   monrustic-agent genkey
   ```

3. Put the configuration into the config file (readable only by root and `monrustic-agent`) (see [`config/agent.yaml`](config/agent.yaml)) and
   start the agent.

On Linux and BSD the agent runs as the unprivileged system user `monrustic-agent`. The config file
holds the agent's private key, so only root and this user may read it. Plugins belong to root.

### Linux (without packages)

```sh
useradd --system --home-dir /nonexistent --no-create-home --shell /usr/sbin/nologin monrustic-agent
install -d /opt/monrustic-agent/bin /etc/monrustic /var/lib/monrustic/plugins
install -m 0755 target/release/monrustic-agent /opt/monrustic-agent/bin/
install -m 0640 -g monrustic-agent config/agent.yaml /etc/monrustic/agent.yaml     # then edit it
install -m 0644 deploy/monrustic-agent.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now monrustic-agent
```

### FreeBSD and other BSDs

```sh
pw useradd monrustic-agent -d /nonexistent -s /usr/sbin/nologin -c "Monrustic agent"
install -d /usr/local/etc/monrustic /var/lib/monrustic/plugins
install -m 0755 target/release/monrustic-agent /usr/local/bin/
install -m 0640 -g monrustic-agent config/agent.yaml /usr/local/etc/monrustic/agent.yaml   # then edit it
install -m 0555 deploy/freebsd/monrustic_agent /usr/local/etc/rc.d/     # FreeBSD
sysrc monrustic_agent_enable=YES && service monrustic_agent start
```

### Windows

Copy `monrustic-agent.exe` into an installation directory (e.g. `C:\Program Files\Monrustic`),
create `agent.yaml` and a `plugins` folder next to it, then, as administrator:

```bat
monrustic-agent.exe service install
```

This installs and starts the automatically started service *Monrustic Agent*; it logs to
`monrustic-agent.log` in the installation directory. `monrustic-agent.exe service uninstall`
removes it.

## Commands

| Command | Description |
|---|---|
| `monrustic-agent [--config FILE] run` | Connect to the server and report (default) |
| `monrustic-agent check` | Run all checks and plugins once and print the results, without the server |
| `monrustic-agent genkey` | Generate a new keypair |
| `monrustic-agent pubkey` | Print the public key of the configured private key |
| `monrustic-agent service install\|uninstall` | Windows service |

Default config file: `/etc/monrustic/agent.yaml` (Linux), `/usr/local/etc/monrustic/agent.yaml`
(BSD), `agent.yaml` next to the executable (Windows).

## Built-in checks

| Service | Description | Default thresholds (warning / critical) |
|---|---|---|
| `CPU` | CPU usage since the previous report | 85 % / 95 % |
| `MEMORY` | Used memory | 85 % / 95 % |
| `SWAP` | Used swap (OK when there is none) | 50 % / 80 % |
| `DISK <mount point>` | Used space of every file system (bind mounts once) | 85 % / 95 % |
| `LOAD` | Load average per CPU core (Linux/BSD) | 2 / 4 |
| `UPTIME` | Time since boot; not OK for a while after a reboot | below 10 min / off |

Thresholds, excluded mount points and file systems are set under `checks:` in the configuration;
every check can be disabled with `enabled: false`.

## Plugins

Put scripts or programs into the plugin directory: `/var/lib/monrustic/plugins` on Linux and BSD,
`plugins\` next to `monrustic-agent.exe` on Windows. The agent checks the directory every 15 seconds;
no restart is needed.

A file is a plugin when it contains the marker `PLUGIN_NAME=<NAME>`, usually in a comment. Its
results are reported as the service `<NAME>`. A plugin named like a built-in check (e.g. `MEMORY`)
replaces it.

```sh
#!/bin/sh
# PLUGIN_NAME=SYSTEMD_UNITS
# PLUGIN_INTERVAL=120    (optional, seconds; default: the agent's interval)
# PLUGIN_TIMEOUT=10      (optional, seconds; default: plugins.timeout)
failed=$(systemctl list-units --state=failed --no-legend --plain | wc -l)
if [ "$failed" -gt 0 ]; then
    echo "$failed failed units | failed=$failed;;1"
    exit 2
fi
echo "No failed units | failed=0;;1"
```

Plugins follow the Nagios plugin convention:

* **Exit code**: `0` OK, `1` WARNING, `2` CRITICAL, everything else UNKNOWN. A plugin that exceeds
  its timeout is killed (including its child processes on Linux/BSD) and reported CRITICAL.
* **Output**: stdout, followed by stderr, is the service message (up to 8 KiB).
* **Perfdata**: `label=value[unit];warn;crit` after a `|` on the first line becomes metrics with charts.

How a plugin is executed:

* Files with the executable bit (Linux/BSD) or `.exe` files (Windows) run directly, so a shebang
  line selects the interpreter.
* Other files run by their extension: `.py` (python3 / python), `.pl` (perl), `.sh` (sh),
  `.bash`, `.rb`, `.php`, `.js` (node), `.lua`, `.rs` (rust-script), `.ps1` (powershell / pwsh),
  `.bat` / `.cmd` (cmd), `.vbs` (cscript).
* The working directory is the plugin directory; `MONRUSTIC_HOSTNAME` and
  `MONRUSTIC_PLUGIN_NAME` are set in the environment.

Compiled plugins (Rust, Go, C, ...) must contain the marker in their binary. In Rust, a `#[used]`
static keeps it from being optimized away (see [`examples/rust-plugin`](examples/rust-plugin)):

```rust
#[used]
static PLUGIN_NAME: [u8; 22] = *b"PLUGIN_NAME=PROCESSES\n";
```

More examples are in [`examples/plugins`](examples/plugins) (Python, Perl, shell, PowerShell).

**Security**: plugins run as the agent's user (`monrustic-agent` on Linux and BSD, LocalSystem on
Windows). On Linux and BSD the agent only runs plugins, and only uses a plugin directory, owned by
root (or the agent's user) and not writable by group or others; other files are skipped with a
warning. Set `plugins.strict_permissions: false` to turn this off.

Plugins that need root for a single command can use `sudo` with a narrow rule, e.g. in
`/etc/sudoers.d/monrustic-agent`:

```
monrustic-agent ALL=(root) NOPASSWD: /usr/sbin/smartctl -H /dev/sda
```

## License

AGPL-3.0, see [LICENSE](LICENSE).
