# edex-link-relay: built from the eDEX-DE workspace root:
#   docker build -f link-relay/Dockerfile -t ghcr.io/edex-os/edex-link-relay .
FROM rust:1-slim AS build
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends cmake clang make pkg-config && rm -rf /var/lib/apt/lists/*
COPY . .
RUN cargo build --release -p link-relay --bin edex-link-relay

FROM debian:stable-slim
RUN useradd --system --uid 10001 relay && mkdir /data && chown relay /data
COPY --from=build /src/target/release/edex-link-relay /usr/local/bin/edex-link-relay
USER relay
VOLUME /data
EXPOSE 8080
ENV EDEX_RELAY_LISTEN=0.0.0.0:8080 EDEX_RELAY_STATE=/data/registrations.json
ENTRYPOINT ["/usr/local/bin/edex-link-relay"]
