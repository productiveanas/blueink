# Multi-stage Dockerfile for the self-hostable BlueInk Zero-Disk E2E Blind Relay
FROM rust:1.85-slim-bookworm AS builder
WORKDIR /src

RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# Ensure embedded static asset directory exists for headless CLI builds
COPY apps/web/dist ./apps/web/dist

RUN cargo build --release --bin blueink

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /nonexistent --shell /usr/sbin/nologin blueink

COPY --from=builder /src/target/release/blueink /usr/local/bin/blueink

USER blueink
ENV BLUEINK_RELAY_PORT=4320
EXPOSE 4320

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -fsS "http://127.0.0.1:${BLUEINK_RELAY_PORT:-4320}/healthz" || exit 1

ENTRYPOINT ["/usr/local/bin/blueink", "relay"]
CMD ["--port", "4320"]
