# monrustic-agent Helm chart

Runs the [Monrustic](https://monrustic.net) agent on Kubernetes nodes as a
DaemonSet. Each node reports to the Monrustic server as a host of its own.

## How it works

- Monrustic authenticates every host by its host name and key pair. The chart
  therefore needs one private key per node. Pods find their key by node name
  (`spec.nodeName`).
- An init container writes `/etc/monrustic/agent.yaml` from the chart's
  configuration and adds that node's `hostname` and `private_key`. It also
  copies the plugins into the plugin directory with the permissions the agent
  requires (`strict_permissions`).
- The agent runs as the unprivileged `monrustic-agent` user (uid 999) with a
  read-only root file system and no capabilities. It opens no port and only
  connects out to the server (TCP 7071).
- CPU, MEMORY, SWAP, LOAD and UPTIME come from `/proc`, so they show the node
  and not the container. With `hostRoot.enabled` (the default), the node's root
  file system is mounted read-only at `/host`. DISK then reports the node's file
  systems as `DISK /host`, `DISK /host/var`, and so on.
- System Packages is disabled. In a container it would check the image's
  packages, not the node's.

## Container image

No official image is published yet. Build one from the repository root and
push it to a registry your cluster can pull from:

```bash
docker build -t registry.example.com/monrustic-agent:0.4.0 .
docker push registry.example.com/monrustic-agent:0.4.0
```

Then set `image.repository` and `image.tag`.

## Setup

1. In the Monrustic web interface, enable **Settings > Allow Monrustic agents
   to connect** and note the server's public key.
2. Add one host per Kubernetes node with **Active monitoring**. By default the
   host name is the node name followed by `hostnameSuffix`. Generate a key pair
   for each host, or run `monrustic-agent genkey` and paste the public key.
3. Put the private keys in your values (or in a Secret, see below) and install
   the chart:

```yaml
# values-prod.yaml
image:
  repository: registry.example.com/monrustic-agent
  tag: "0.4.0"
server: "monitoring.example.com:7071"
serverPublicKey: "<server public key>"
hostnameSuffix: ".k8s.example.com"
nodes:
  worker-1:
    privateKey: "<private key of worker-1.k8s.example.com>"
  worker-2:
    privateKey: "<private key>"
    hostname: "db-node.example.com"   # optional, overrides the default name
```

```bash
helm install monrustic-agent deploy/helm/monrustic-agent \
  --namespace monitoring --create-namespace -f values-prod.yaml
```

### Keys from an existing Secret

To keep private keys out of your values, create a Secret with one key per node
name whose value is that node's private key:

```bash
kubectl -n monitoring create secret generic monrustic-agent-keys \
  --from-literal=worker-1='<private key>' \
  --from-literal=worker-2='<private key>'
```

Then set `existingSecret: monrustic-agent-keys`. Keep listing the nodes under
`nodes` (without `privateKey`) so the agents are only scheduled on them.

The Secret can come from any secret manager, e.g. a Sealed Secret or an
ExternalSecret, which keeps the keys out of Git in plain text.

### Node selection

With `restrictToConfiguredNodes: true` (the default), agents run only on the
nodes listed under `nodes`. The chart matches them by the
`kubernetes.io/hostname` label, which on most clusters equals the node name.
If you set `affinity.nodeAffinity` yourself, it replaces this rule.

A pod on a node without a private key does not start. Its init container logs
`no private key for node ...`.

The default `tolerations` let the agent run on every node, control plane
included.

## Limitations

Agents are bound to node names. A node that joins later, for example from a
cluster autoscaler or a rolling node replacement, gets no agent until it has
a host in Monrustic, a key in the Secret and an entry under `nodes`.

## Plugins

Plugins go under `plugins`, by file name. They run as the agent's user inside
the container, so they can only use tools that are in the image (sh, python3
and perl in the image built from the Dockerfile).

```yaml
plugins:
  check_kubelet.sh: |
    #!/bin/sh
    # PLUGIN_NAME=KUBELET
    if [ -d /host/var/lib/kubelet ]; then echo "OK - kubelet directory present"; exit 0; fi
    echo "CRITICAL - kubelet directory missing"; exit 2
```

See <https://monrustic.net/docs/agent-plugins.html> for the plugin format.

## Values

| Key | Default | Description |
| --- | --- | --- |
| `image.repository` | `ghcr.io/gyptazy/monrustic-agent` | Image repository |
| `image.tag` | chart `appVersion` | Image tag |
| `server` | `""` | Server address and agent port, e.g. `monitoring.example.com:7071` (required) |
| `serverPublicKey` | `""` | Public key of the server (required) |
| `hostnameSuffix` | `""` | Appended to the node name to form the host name |
| `nodes` | `{}` | Per node: `privateKey` and optional `hostname` |
| `existingSecret` | `""` | Secret with one private key per node name |
| `restrictToConfiguredNodes` | `true` | Schedule only on the nodes under `nodes` |
| `config` | see `values.yaml` | `agent.yaml` settings: interval, plugins, checks, logging |
| `plugins` | `{}` | Plugin files by name |
| `hostRoot.enabled` | `true` | Mount the node's `/` read-only at `/host` for the DISK check |
| `hostNetwork`, `hostPID` | `false` | Use the node's network or PID namespace |
| `podSecurityContext`, `securityContext` | non-root, read-only | Security settings of the pod and the agent container |
| `resources` | 10m CPU, 16Mi/64Mi memory | Resources of the agent and the init container |
| `tolerations` | `[{operator: Exists}]` | Run on every node |
| `nodeSelector`, `affinity`, `priorityClassName` | empty | Scheduling |
| `extraEnv`, `extraVolumes`, `extraVolumeMounts` | `[]` | Additional environment and volumes of the agent container |

`RUST_LOG` in `extraEnv` overrides `config.logging.level`.
