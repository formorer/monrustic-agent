# Container image of the Monrustic agent, used by the Helm chart in deploy/helm/monrustic-agent.
#
#   docker build -t monrustic-agent .
#
# The agent reads its configuration from /etc/monrustic/agent.yaml and plugins from
# /var/lib/monrustic/plugins, as in the packages.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
# python3 and perl so the example plugins run; ca-certificates for plugins that use HTTPS.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates python3 perl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 999 monrustic-agent \
    && useradd --system --uid 999 --gid monrustic-agent --home-dir /nonexistent --no-create-home \
       --shell /usr/sbin/nologin monrustic-agent \
    && install -d -m 0750 -g monrustic-agent /etc/monrustic \
    && install -d -m 0755 /var/lib/monrustic/plugins
COPY --from=build /src/target/release/monrustic-agent /usr/bin/monrustic-agent
COPY config/agent.yaml /etc/monrustic/agent.yaml
RUN chgrp monrustic-agent /etc/monrustic/agent.yaml && chmod 0640 /etc/monrustic/agent.yaml

USER monrustic-agent
ENTRYPOINT ["/usr/bin/monrustic-agent"]
CMD ["--config", "/etc/monrustic/agent.yaml", "run"]
