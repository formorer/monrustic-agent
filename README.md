# Monrustic - Because easy monitoring is fantastic!
## Monrustic Agent
<img align="left" src="https://i.ibb.co/Vcn48x8Q/monrustic.png"/>

<br clear="left">

<p float="center">
  <img src="https://img.shields.io/github/license/gyptazy/monrustic-agent"/>
  <img src="https://img.shields.io/github/contributors/gyptazy/monrustic-agent"/>
  <img src="https://img.shields.io/github/last-commit/gyptazy/monrustic-agent/main"/>
  <img src="https://img.shields.io/github/issues-raw/gyptazy/monrustic-agent"/>
  <img src="https://img.shields.io/github/issues-pr/gyptazy/monrustic-agent"/>
</p>

The agent of [Monrustic](https://monrustic.net), a lightweight monitoring system written in Rust. It runs on
hosts using **active** monitoring and reports their state to the Monrustic server: CPU, memory,
swap, disks, load, uptime and pending updates, plus the results of your own plugins in any language. Running the Agent requires at least running a [Monrustic server](https://github.com/gyptazy/monrustic-server) instance.

Supported platforms: **Linux**, **FreeBSD / OpenBSD / NetBSD / DragonFly BSD** and **Windows**.

## TOC
- [Features](#features)
- [How it works](#how-it-works)
- [Quick Start (on Debian)](#quick-start-on-debian)
- [Installation](#installation)
  - [Debian Repository](#debian-repository)
  - [Debian Package](#debian-package)
  - [RedHat Package](#redhat-package)
  - [FreeBSD Package](#freebsd-package)
  - [Windows](#windows)
  - [Manual Installation](#manual-installation)
  - [Kubernetes (Helm)](#kubernetes-helm)
  - [From Source](#from-source)
  - [Package Contents](#package-contents)
- [Ports & Firewalling](#ports--firewalling)
- [REST API](#rest-api)
- [Documentation](#documentation)
  - [Commands](#commands)
  - [Built-in Checks](#built-in-checks)
  - [System Packages](#system-packages)
  - [Plugins](#plugins)
- [Docs](#Docs)
- [License](#license)
- [Community & Support](#community--support)
- [Author](#author)

## Features
* **Lightweight**: a single Rust binary without runtime dependencies, running as an unprivileged system user
* **Active monitoring** of Linux, FreeBSD / OpenBSD / NetBSD / DragonFly BSD and Windows hosts
* **Built-in checks**:
  * CPU, memory and swap usage
  * Disk usage of every file system
  * Load average per CPU core (Linux/BSD)
  * Uptime, to spot recent reboots
  * Pending package updates and security updates (apt, yum/dnf, pkg, Windows Update)
* **Plugins** in any language (shell, Python, Perl, PowerShell, compiled binaries, ...), following the Nagios plugin convention including performance data; picked up without a restart
* **Secure by design**:
  * Authenticated and encrypted connections with the Noise protocol (Curve25519, ChaCha20-Poly1305, BLAKE2s), the building blocks WireGuard uses
  * Only outgoing connections; the agent opens no listening port
  * Plugins only run when they are owned by root and not writable by others
* **Reliable**: results that cannot be delivered are kept and sent after reconnecting
* **Packages** for Debian/Ubuntu, RHEL-based systems and FreeBSD (amd64 and aarch64), plus a Windows service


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


## Quick Start (on Debian)
A Debian host can be connected to an existing Monrustic server in less than 5 minutes, using only the web interface and the agent's command line. The example host is `web01.example.com`, the server `monitoring.example.com`.

**1. Prepare the server (once).** As an administrator, open **Settings → Agents** in the web interface and check that **Allow Monrustic agents to connect** is enabled. Agents connect to TCP port **7071** of the server, so allow it in any firewall between host and server.

**2. Install the agent on the host:**

```
wget https://github.com/gyptazy/monrustic-agent/releases/download/v0.4.0/monrustic-agent_0.4.0-1_amd64.deb
apt-get -y install ./monrustic-agent_0.4.0-1_amd64.deb
```

**3. Add the host.** In the web interface, go to **Hosts → Add host**, enter the name exactly as the agent reports it (the output of `hostname` on the host; case does not matter), select monitoring **Active** and save. Monrustic immediately shows a ready configuration for the agent:

```yaml
server: "monitoring.example.com:7071"
server_public_key: "..."
hostname: "web01.example.com"
private_key: "..."
```

> [!CAUTION]
> The private key is shown only once, so copy it right away! If it gets lost, click **New key pair** on the host's page; the old key stops working.

**4. Configure, test and start the agent.** Replace these four lines at the top of `/etc/monrustic/agent.yaml` with the configuration from the web interface, then run:

```sh
# Built-in checks and plugins once, as the agent's user, without the server:
runuser -u monrustic-agent -- monrustic-agent --config /etc/monrustic/agent.yaml check

systemctl enable --now monrustic-agent
journalctl -u monrustic-agent -f      # expect: connected to monitoring.example.com:7071 as host '...'
```

Within a minute the host's page shows the agent as connected, and the host has the services `AGENT`, `CPU`, `MEMORY`, `SWAP`, `LOAD`, `UPTIME`, `System Packages` and one `DISK <mount>` per file system.

If you prefer that the private key never leaves the host, generate the keypair there with `monrustic-agent genkey`, click **Use agent's public key** on the host's page and paste the `public_key`. The `server_public_key` is shown under **Settings → Agents → Server public key**.

**If the agent does not connect:** for an unknown host name or a wrong key the server does not answer at all, so the agent only logs a connection error and retries. A known host that is not accepted gets an explicit `server ... refused host '...'` with the reason. Check that

* the host exists in Monrustic with **Active** monitoring and is enabled,
* its name matches the agent's `hostname` (the agent logs `starting as host '...'` on start),
* `private_key` belongs to the public key shown on the host's page (`monrustic-agent pubkey` prints it) and `server_public_key` matches **Settings → Agents**,
* port 7071 of the server is reachable from the host (`nc -zv monitoring.example.com 7071`),
* agents are allowed in **Settings → Agents**.

## Installation
Every [release](https://github.com/gyptazy/monrustic-agent/releases) provides packages for x86_64 and aarch64, a tarball with the binary, FreeBSD packages and a Windows `.zip`. The Linux binaries need glibc 2.28 or newer: Debian 10+, Ubuntu 20.04+, RHEL / Rocky / AlmaLinux 8+.

### Debian Repository
The official Monrustic Debian packages are shipped via the [gyptazy.com](https://gyptazy.com) open-source solutions repository. You can add the repository and install the packages by running the following commands:

```
# Add the official gyptazy.com repository
curl https://git.gyptazy.com/api/packages/gyptazy/debian/repository.key -o /etc/apt/keyrings/gyptazy.asc
echo "deb [signed-by=/etc/apt/keyrings/gyptazy.asc] https://packages.gyptazy.com/api/packages/gyptazy/debian trixie main" | sudo tee -a /etc/apt/sources.list.d/gyptazy.list
apt-get update

# Install Monrustic agent
apt-get install -y monrustic-agent
```

### Debian Package
```sh
wget https://github.com/gyptazy/monrustic-agent/releases/download/v<VERSION>/monrustic-agent_<VERSION>-1_amd64.deb
apt-get -y install ./monrustic-agent_<VERSION>-1_amd64.deb
systemctl enable --now monrustic-agent
```

### RedHat Package
```sh
wget https://github.com/gyptazy/monrustic-agent/releases/download/v<VERSION>/monrustic-agent-<VERSION>-1.x86_64.rpm
dnf install ./monrustic-agent-<VERSION>-1.x86_64.rpm
systemctl enable --now monrustic-agent
```

Enter the configuration from the web interface into `/etc/monrustic/agent.yaml` before starting the agent. Upgrades restart a running agent.

### FreeBSD Package
There is a package per FreeBSD major version and architecture (amd64, aarch64); pkg only installs the one built for the running major version and architecture:

```sh
fetch https://github.com/gyptazy/monrustic-agent/releases/download/v<VERSION>/monrustic-agent-<VERSION>-freebsd14-amd64.pkg
pkg add ./monrustic-agent-<VERSION>-freebsd14-amd64.pkg
sysrc monrustic_agent_enable=YES
service monrustic_agent start
```

Enter the configuration from the web interface into `/usr/local/etc/monrustic/agent.yaml` before starting the agent. The agent runs as `monrustic-agent` under daemon(8), which restarts it if it exits; its log goes to syslog (`/var/log/messages`). As usual on FreeBSD, upgrades do not restart the agent: `service monrustic_agent restart`. Removing the package stops it.

### Windows
Unpack the `monrustic-agent-<VERSION>-x86_64-windows.zip` archive into an installation directory (e.g. `C:\Program Files\Monrustic`). It contains `monrustic-agent.exe`, an `agent.yaml` and a `plugins` folder. Enter the configuration from the web interface into `agent.yaml`, then run as administrator:

```bat
monrustic-agent.exe service install
```

This installs and starts the automatically started service *Monrustic Agent*; it logs to `monrustic-agent.log` in the installation directory. `monrustic-agent.exe service uninstall` removes it.

### Manual Installation
When running the Monrustic agent on a system that is not officially supported and packaged, you can perform a manual installation. Therefore, simply grab the generic `monrustic-agent-<VERSION>-x86_64-linux.tar.gz` archive and run the following commands:

```sh
wget https://github.com/gyptazy/monrustic-agent/releases/download/v<VERSION>/monrustic-agent-<VERSION>-x86_64-linux.tar.gz
tar xfvz monrustic-agent-<VERSION>-x86_64-linux.tar.gz
cd monrustic-agent-<VERSION>
useradd --system --home-dir /nonexistent --no-create-home --shell /usr/sbin/nologin monrustic-agent
install -d /etc/monrustic /var/lib/monrustic/plugins
install -m 0755 monrustic-agent /usr/bin/
install -m 0640 -g monrustic-agent config/agent.yaml /etc/monrustic/agent.yaml     # then edit it
install -m 0644 monrustic-agent.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now monrustic-agent
```

On FreeBSD and other BSDs without packages:

```sh
pw useradd monrustic-agent -d /nonexistent -s /usr/sbin/nologin -c "Monrustic agent"
install -d /usr/local/etc/monrustic /var/lib/monrustic/plugins
install -m 0755 monrustic-agent /usr/local/bin/
install -m 0640 -g monrustic-agent config/agent.yaml /usr/local/etc/monrustic/agent.yaml   # then edit it
install -m 0555 freebsd/monrustic_agent /usr/local/etc/rc.d/     # FreeBSD
sysrc monrustic_agent_enable=YES && service monrustic_agent start
```

### Kubernetes (Helm)
The Helm chart in [`deploy/helm/monrustic-agent`](deploy/helm/monrustic-agent) runs the agent as a DaemonSet, one agent per node. Each node is its own host in Monrustic with its own key pair. Build the image from the [`Dockerfile`](Dockerfile), then install the chart:

```sh
helm install monrustic-agent deploy/helm/monrustic-agent -n monitoring --create-namespace -f values.yaml
```

The chart's [README](deploy/helm/monrustic-agent/README.md) covers keys, host names, disks of the node and plugins.

### From Source
```sh
cargo build --release
```

The binary is `target/release/monrustic-agent` (`.exe` on Windows). After building, follow the instructions from the manual installation chapter. Packages are built with [cargo-deb](https://github.com/kornelski/cargo-deb) and [cargo-generate-rpm](https://github.com/cat-in-136/cargo-generate-rpm) (`cargo deb`, `cargo generate-rpm`), the FreeBSD package on FreeBSD with `sh packaging/freebsd/build-pkg.sh` after `cargo build --release`. It also packages a binary cross-built for another architecture (`build-pkg.sh <binary> <output directory> aarch64`); see [`.github/workflows/build.yml`](.github/workflows/build.yml).

### Package Contents
Following files are shipped by the Monrustic agent packages, which also create the user `monrustic-agent`:

| Path (Linux) | Path (FreeBSD) | Content |
|---|---|---|
| `/usr/bin/monrustic-agent` | `/usr/local/bin/monrustic-agent` | the agent |
| `/etc/monrustic/agent.yaml` | `/usr/local/etc/monrustic/agent.yaml` | configuration (`root:monrustic-agent`, mode 0640; kept on upgrades) |
| `/var/lib/monrustic/plugins/` | `/var/lib/monrustic/plugins/` | your plugins |
| `/usr/lib/systemd/system/monrustic-agent.service` | `/usr/local/etc/rc.d/monrustic_agent` | systemd unit / rc.d script |
| `/usr/share/doc/monrustic-agent/examples/plugins/` | `/usr/local/share/examples/monrustic-agent/plugins/` | example plugins |

On FreeBSD, `agent.yaml` is created from `agent.yaml.sample` and kept on removal when it was edited.


## Ports & Firewalling
The Monrustic agent opens no listening port and needs no incoming connections. It only connects out to the Monrustic server:

| Port | Protocol | Direction | Destination | Purpose |
|------|----------|-----------|-------------|---------|
| 7071 | TCP (Noise protocol) | Outbound | Monrustic server | Results, authenticated and encrypted |
| 80 / 443 | TCP (HTTP/HTTPS) | Outbound | Package repositories, Windows Update / WSUS | Pending updates (`System Packages` check) |

The server port is set with `server:` in the agent's configuration and must match `agents.listen` of the server. The `System Packages` check uses the system's package manager and therefore the repositories it is configured for: yum, dnf and Windows Update fetch their metadata themselves, while apt and pkg use the lists refreshed by `apt-daily.timer` and `pkg update`. Plugins may of course open further connections of their own.

## REST API
The agent itself has no API; it is managed through the REST API of the Monrustic server. External tools (Ansible, scripts) use an API key created under **My account → API keys** of the server:

```sh
curl -H "Authorization: Bearer mrk_..." http://monitoring.example.com:8080/api/agent-server
```

| Endpoint | Methods |
|---|---|
| `/api/hosts`, `/api/hosts/{id}` | create hosts with *active* monitoring |
| `/api/hosts/{id}/agent-key` | generate an agent keypair (POST), set the agent's public key (PUT), remove it (DELETE) |
| `/api/agent-server` | server public key and agent ports |
| `/api/services`, `/api/services/{id}/history` | the results reported by the agent |

See the [Monrustic server](https://github.com/gyptazy/monrustic-server) for all endpoints.

## Documentation
### Commands

| Command | Description |
|---|---|
| `monrustic-agent [--config FILE] run` | Connect to the server and report (default) |
| `monrustic-agent check` | Run all checks and plugins once and print the results, without the server |
| `monrustic-agent genkey` | Generate a new keypair |
| `monrustic-agent pubkey` | Print the public key of the configured private key |
| `monrustic-agent service install\|uninstall` | Windows service |

Default config file: `/etc/monrustic/agent.yaml` (Linux), `/usr/local/etc/monrustic/agent.yaml` (BSD), `agent.yaml` next to the executable (Windows). See [`config/agent.yaml`](config/agent.yaml) for all options. On Linux and BSD the agent runs as the unprivileged system user `monrustic-agent`. The config file holds the agent's private key, so only root and this user may read it.

### Built-in Checks

| Service | Description | Default thresholds (warning / critical) |
|---|---|---|
| `CPU` | CPU usage since the previous report | 85 % / 95 % |
| `MEMORY` | Used memory | 85 % / 95 % |
| `SWAP` | Used swap (OK when there is none) | 50 % / 80 % |
| `DISK <mount point>` | Used space of every file system (bind mounts once) | 85 % / 95 % |
| `LOAD` | Load average per CPU core (Linux/BSD) | 2 / 4 |
| `UPTIME` | Time since boot; not OK for a while after a reboot | below 10 min / off |
| `System Packages` | Pending package updates, checked hourly (see below) | 1 update / any security update |

Thresholds, excluded mount points and file systems are set under `checks:` in the configuration; every check can be disabled with `enabled: false`.

### System Packages
The agent asks the system's package manager which updates its configured repositories offer. It only reads; nothing is installed, and the package lists are not refreshed as root.

| System | Command | Security updates |
|---|---|---|
| Debian, Ubuntu | `apt-get -s dist-upgrade` (simulation) | from `*-security` suites |
| RHEL, Rocky, AlmaLinux, Fedora | `yum check-update`, or `dnf` without yum | `check-update --security` (needs updateinfo) |
| FreeBSD | `pkg version -RU` against the repository catalogue | `pkg audit`: installed packages with known vulnerabilities |
| Windows | Windows Update API (also WSUS) | category *Security Updates* or an MSRC severity |

Settings under `checks.system_packages`: WARNING from `warning` pending updates (default 1), CRITICAL from `critical` (default 0: off) or with any pending security update (`security_critical: true`). The message lists the packages; perfdata `updates` and `security` give charts. The check runs every `interval` seconds (default 3600), first about 30 seconds after the start; a package manager that takes longer than `timeout` (default 600) is stopped and the check is UNKNOWN. Systems without a supported package manager (OpenBSD, NetBSD, other Linux distributions) do not report the service.

The results are only as fresh as the package lists: on Debian and Ubuntu, `apt-daily.timer` refreshes them (enabled by default); on FreeBSD the repository catalogue is updated by `pkg update` and the vulnerability database by the daily `periodic` security run (`pkg audit -F`). yum and dnf fetch the repository metadata themselves into a cache in `/var/tmp`.

### Plugins
Put scripts or programs into the plugin directory: `/var/lib/monrustic/plugins` on Linux and BSD, `plugins\` next to `monrustic-agent.exe` on Windows. The agent checks the directory every 15 seconds; no restart is needed.

A file is a plugin when it contains the marker `PLUGIN_NAME=<NAME>`, usually in a comment. Its results are reported as the service `<NAME>`; quote names with spaces (`PLUGIN_NAME="Backup Status"`). A plugin named like a built-in check (e.g. `MEMORY` or `"System Packages"`) replaces it.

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

* **Exit code**: `0` OK, `1` WARNING, `2` CRITICAL, everything else UNKNOWN. A plugin that exceeds its timeout is killed (including its child processes on Linux/BSD) and reported CRITICAL.
* **Output**: stdout, followed by stderr, is the service message (up to 8 KiB).
* **Perfdata**: `label=value[unit];warn;crit` after a `|` on the first line becomes metrics with charts.

How a plugin is executed:

* Files with the executable bit (Linux/BSD) or `.exe` files (Windows) run directly, so a shebang line selects the interpreter.
* Other files run by their extension: `.py` (python3 / python), `.pl` (perl), `.sh` (sh), `.bash`, `.rb`, `.php`, `.js` (node), `.lua`, `.rs` (rust-script), `.ps1` (powershell / pwsh), `.bat` / `.cmd` (cmd), `.vbs` (cscript).
* The working directory is the plugin directory; `MONRUSTIC_HOSTNAME` and `MONRUSTIC_PLUGIN_NAME` are set in the environment.

Compiled plugins (Rust, Go, C, ...) must contain the marker in their binary. In Rust, a `#[used]` static keeps it from being optimized away (see [`examples/rust-plugin`](examples/rust-plugin)):

```rust
#[used]
static PLUGIN_NAME: [u8; 22] = *b"PLUGIN_NAME=PROCESSES\n";
```

More examples are in [`examples/plugins`](examples/plugins) (Python, Perl, shell, PowerShell).

> [!IMPORTANT]
> Plugins run as the agent's user (`monrustic-agent` on Linux and BSD, LocalSystem on Windows). On Linux and BSD the agent only runs plugins, and only uses a plugin directory, owned by root (or the agent's user) and not writable by group or others; other files are skipped with a warning. Set `plugins.strict_permissions: false` to turn this off.

Plugins that need root for a single command can use `sudo` with a narrow rule, e.g. in `/etc/sudoers.d/monrustic-agent`:

```
monrustic-agent ALL=(root) NOPASSWD: /usr/sbin/smartctl -H /dev/sda
```

## Docs
More information and details can be found in the official Monrustic docs at: [monrustic.net/docs](https://monrustic.net/docs).

## License
AGPL-3.0, see [LICENSE](LICENSE).

## Community & Support
Have questions, ideas, or need help with Monrustic?  
There are multiple ways to get support and connect with the community.

[Join the Monrustic Discord server](https://discord.gg/p9UxdMnx) for real-time discussions, help, and exchange with other users.

If you found a bug, want to request a feature, or suggest an improvement, please [create](https://github.com/gyptazy/monrustic-agent/issues) an issue on GitHub. Your feedback is invaluable in making Monrustic better for everyone!

## Author
* [Florian Paul Azim Hoberg (gyptazy)](https://gyptazy.com/monrustic/)
* [monrustic.net](https://monrustic.net)
