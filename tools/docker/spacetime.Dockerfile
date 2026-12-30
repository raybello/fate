# SpacetimeDB for the dev stack (FATE-65, ADR 0010: non-production use, which
# the BSL allows): the pinned v2.19.0 standalone release with the Fate module
# (backend/spacetime, dev build) published at start as database `fate-meta`.
#
#   docker build -f tools/docker/spacetime.Dockerfile -t fate-spacetime .
FROM rust:1-bookworm AS module
ARG JOBS=2
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/backend/spacetime/target \
    cd backend/spacetime \
 && rustup target add wasm32-unknown-unknown \
 && CARGO_BUILD_JOBS=$JOBS CARGO_PROFILE_RELEASE_DEBUG=0 \
    cargo build --release --target wasm32-unknown-unknown --features conformance \
 && cp target/wasm32-unknown-unknown/release/fate_spacetime_module.wasm /fate.wasm

FROM debian:bookworm-slim
ARG TARGETARCH
RUN apt-get update -q && apt-get install -y -q --no-install-recommends ca-certificates curl openssl \
 && rm -rf /var/lib/apt/lists/*
RUN case "$TARGETARCH" in \
      arm64) a=aarch64-unknown-linux-gnu ;; \
      *) a=x86_64-unknown-linux-gnu ;; \
    esac \
 && mkdir -p /opt/spacetime \
 && curl -fsSL "https://github.com/clockworklabs/SpacetimeDB/releases/download/v2.19.0/spacetime-$a.tar.gz" \
    | tar -xz -C /opt/spacetime
COPY --from=module /fate.wasm /opt/fate.wasm
COPY tools/docker/spacetime-entry.sh /usr/local/bin/spacetime-entry
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/spacetime-entry"]
