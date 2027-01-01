# syntax=docker/dockerfile:1

# -----------------------------------------------------------------------------
# Builder
# -----------------------------------------------------------------------------
# Pinned to the repo toolchain (rust-toolchain.toml: nightly-2026-02-14).
FROM docker.io/library/rust:1-bookworm AS builder

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Install the exact nightly toolchain used by the project.
RUN rustup toolchain install nightly-2026-02-14 --profile minimal \
    && rustup default nightly-2026-02-14

WORKDIR /app

# Dependency cache layer (workspace-aware).
COPY Cargo.toml Cargo.lock build.rs ./
COPY crates ./crates
COPY benches ./benches
COPY examples ./examples
RUN mkdir -p src \
    && printf 'fn main() {}\n' > src/main.rs \
    && printf 'pub fn _dummy() {}\n' > src/lib.rs \
    && cargo build --release --locked --bin zumic || true \
    && rm -rf src

# Build the actual binary.
COPY src ./src
RUN cargo build --release --locked --bin zumic

# -----------------------------------------------------------------------------
# Runtime
# -----------------------------------------------------------------------------
FROM docker.io/library/debian:bookworm-slim AS runtime

LABEL org.opencontainers.image.title="Zumic" \
      org.opencontainers.image.description="Zumic in-memory data store (dev preview)" \
      org.opencontainers.image.source="https://github.com/MiCkEyZzZ/zumic" \
      org.opencontainers.image.licenses="Apache-2.0 OR MIT"

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 zumic \
    && useradd --system --uid 10001 --gid 10001 --home-dir /data --shell /usr/sbin/nologin zumic \
    && mkdir -p /data /usr/share/licenses/zumic \
    && chown -R zumic:zumic /data

WORKDIR /data

COPY --from=builder /app/target/release/zumic /usr/local/bin/zumic
COPY LICENSE.MIT LICENSE.APACHE /usr/share/licenses/zumic/

# Defaults for containerized local preview (override via env/compose).
ENV ZUMIC_MODE=memory \
    ZUMIC_STORAGE_TYPE=memory \
    ZUMIC_LISTEN_ADDRESS=0.0.0.0:6174

EXPOSE 6174

# TCP port check (no zumic-cli binary in the image yet).
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/6174"]

USER zumic

ENTRYPOINT ["zumic"]
