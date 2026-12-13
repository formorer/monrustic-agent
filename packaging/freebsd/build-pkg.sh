#!/bin/sh
# Builds the FreeBSD package of the agent with pkg-create(8). Run on FreeBSD:
#
#   cargo build --release
#   sh packaging/freebsd/build-pkg.sh [binary] [output directory] [architecture]
#
# The architecture (amd64 or aarch64) is that of the binary, by default the one of this system;
# a binary cross-built for another architecture can be packaged as well. Writes
# monrustic-agent-<version>-freebsd<major>-<arch>.pkg for the FreeBSD major version of this
# system; pkg only installs a package on the major version it was built for.
set -eu

cd "$(dirname "$0")/../.."
bin=${1:-target/release/monrustic-agent}
out=${2:-dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
major=$(freebsd-version -u | cut -d. -f1)
arch=${3:-$(uname -p)}
etc=/usr/local/etc/monrustic

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stage=$work/stage

install -d "$stage/usr/local/bin" "$stage$etc" "$stage/usr/local/etc/rc.d" \
    "$stage/usr/local/share/doc/monrustic-agent" "$stage/usr/local/share/examples/monrustic-agent/plugins" \
    "$stage/var/lib/monrustic/plugins"
install -m 0755 "$bin" "$stage/usr/local/bin/monrustic-agent"
install -m 0640 config/agent.yaml "$stage$etc/agent.yaml.sample"
install -m 0555 deploy/freebsd/monrustic_agent "$stage/usr/local/etc/rc.d/monrustic_agent"
install -m 0644 README.md "$stage/usr/local/share/doc/monrustic-agent/README.md"
install -m 0644 examples/plugins/* "$stage/usr/local/share/examples/monrustic-agent/plugins/"

{
    echo "bin/monrustic-agent"
    # Copied to agent.yaml by post-install, like the ports' @sample (which needs the ports tree).
    echo "@(root,monrustic-agent,0640) etc/monrustic/agent.yaml.sample"
    echo "etc/rc.d/monrustic_agent"
    echo "share/doc/monrustic-agent/README.md"
    for f in examples/plugins/*; do
        echo "share/examples/monrustic-agent/plugins/$(basename "$f")"
    done
    echo "@dir /var/lib/monrustic/plugins"
    echo "@dir /var/lib/monrustic"
} > "$work/plist"

# Upgrades (pkg add / pkg upgrade) run only the install scripts of the new version. Like ports,
# the package does not restart the agent (pkg also ends processes its scripts leave behind).
cat > "$work/manifest" <<EOF
name: monrustic-agent
version: "$version"
origin: sysutils/monrustic-agent
comment: "Monrustic monitoring agent"
www: "https://monrustic.com"
maintainer: "gyptazy@gyptazy.com"
prefix: /usr/local
abi: "FreeBSD:$major:$arch"
licenselogic: single
licenses: [AGPLv3]
categories: [sysutils]
desc: <<EOD
Reports CPU, memory, swap, disk, load, uptime and pending package updates as well as the
results of custom plugins (scripts or programs in /var/lib/monrustic/plugins) to a Monrustic
server. The connection is authenticated and encrypted with the Noise protocol
(Curve25519, ChaCha20-Poly1305, BLAKE2s).
EOD
scripts: {
  pre-install: <<EOD
if ! pw groupshow monrustic-agent >/dev/null 2>&1; then
    pw groupadd monrustic-agent
fi
if ! pw usershow monrustic-agent >/dev/null 2>&1; then
    pw useradd monrustic-agent -g monrustic-agent -d /nonexistent -s /usr/sbin/nologin -c "Monrustic agent"
fi
EOD
  post-install: <<EOD
# The configuration is created from the sample once; an edited one is kept on upgrades.
if [ ! -f $etc/agent.yaml ]; then
    cp -p $etc/agent.yaml.sample $etc/agent.yaml
fi
EOD
  pre-deinstall: <<EOD
service monrustic_agent onestop >/dev/null 2>&1 || true
# An unchanged configuration goes with the package; an edited one stays.
if cmp -s $etc/agent.yaml $etc/agent.yaml.sample; then
    rm -f $etc/agent.yaml
fi
EOD
}
messages: [
  { type: install, message: <<EOD
Enter the configuration shown by the Monrustic web interface into
$etc/agent.yaml, then start the agent:

  sysrc monrustic_agent_enable=YES
  service monrustic_agent start

Plugins go to /var/lib/monrustic/plugins; examples are in
/usr/local/share/examples/monrustic-agent/plugins.
EOD
  },
  { type: upgrade, message: <<EOD
Restart a running agent to use the new version:

  service monrustic_agent restart
EOD
  }
]
EOF

mkdir -p "$out"
pkg create -M "$work/manifest" -p "$work/plist" -r "$stage" -o "$work"
mv "$work/monrustic-agent-$version.pkg" "$out/monrustic-agent-$version-freebsd$major-$arch.pkg"
echo "$out/monrustic-agent-$version-freebsd$major-$arch.pkg"
