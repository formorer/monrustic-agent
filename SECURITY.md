# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in Monrustic Agent, please **do not open a public GitHub issue**. Instead, report it privately so we can address it before public disclosure.

**Report via GitHub private advisory:**
[https://github.com/gyptazy/monrustic-agent/security/advisories/new](https://github.com/gyptazy/monrustic-agent/security/advisories/new)

Alternatively, you can reach the maintainer by email at the address listed on [https://monrustic.net](https://monrustic.net).

Please include in your report:
- A description of the vulnerability and its potential impact
- Steps to reproduce or a proof-of-concept
- Affected versions
- Any suggested mitigations, if you have them

We aim to acknowledge reports within **3 business days** and to provide a fix or mitigation plan within **14 days** for confirmed issues, depending on severity and complexity.

We kindly ask that you give us a reasonable time to address the issue before any public disclosure (coordinated disclosure).

---

## Supported Versions

Only the latest release receives security fixes. We encourage everyone to run the most recent version.

| Version | Supported |
|---------|-----------|
| Latest  | Yes       |
| Older   | No        |

---

## Security Design

### Agent–Server Communication

The agent connects to the Monrustic server over an encrypted and mutually authenticated channel using the **Noise protocol** (Curve25519 key exchange, ChaCha20-Poly1305 encryption, BLAKE2s hashing) — the same cryptographic building blocks used by WireGuard. The agent holds a static Curve25519 key pair; the server verifies it against a registered public key. The server's public key is configured in the agent at setup time so the agent can authenticate the server.

No monitoring data or credentials travel in plaintext over the network.

### Plugin Execution

Plugins are external scripts or binaries executed by the agent. The agent enforces the following controls:

- **`strict_permissions: true` (default):** The agent refuses to execute plugins whose file or directory permissions are writable by any user other than the owner. This prevents privilege escalation through world-writable plugin files.
- Plugins run as the same user as the agent process (typically a dedicated `monrustic` user).
- Plugin processes are terminated if they exceed the configured timeout, and the entire process group is killed to prevent orphaned child processes.

Only place trusted scripts in the plugin directory. Treat the plugin directory as a privileged location.

### Principle of Least Privilege

The agent process does not require root privileges for its core functionality. The provided systemd unit runs as a dedicated `monrustic` user. If a specific plugin requires elevated access (e.g., reading hardware sensors), grant only the minimum necessary permission (e.g., via `sudo` rules scoped to that specific command).

---

## Hardening Recommendations

- **Keep `strict_permissions: true`** (the default) in `agent.yaml`. Disabling it allows world-writable files to be executed as plugins.
- **Restrict the config file:** `chmod 600 /etc/monrustic/agent.yaml` and ensure it is owned by the `monrustic` service user. The config contains the server address and the agent's private key.
- **Firewall outbound connections** from the agent to only the Monrustic server's IP and agent port (default: 7071/tcp). The agent initiates all connections and does not listen on any port.
- **Review plugin scripts** before placing them in the plugin directory. Plugins run with the privileges of the agent process.
- **Avoid running the agent as root.** If a plugin truly requires root, use a tightly scoped `sudo` rule rather than running the entire agent as root.
- **Keep Monrustic Agent up to date.** Only the latest release receives security fixes.
