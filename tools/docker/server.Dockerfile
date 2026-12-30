# The Fate server image (FATE-65): fate-server-activity, fate-server-world (a
# stub until Phase 4) and fate-tools (the orchestrator and the admin tools),
# built in a Rust stage and copied into a slim runtime. One image, a binary
# per service in docker-compose.dev.yml.
#
#   docker build -f tools/docker/server.Dockerfile -t fate-server .
#
# JOBS caps cargo's parallel jobs: the dev Mac shares its cores.
FROM rust:1-bookworm AS build
ARG JOBS=2
WORKDIR /src
COPY . .
# rust-toolchain.toml pins the toolchain; rustup installs it on first use.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_BUILD_JOBS=$JOBS CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 \
    cargo build --release -p fate-server-activity -p fate-server-world -p fate-tools \
      --bin fate-server-activity --bin fate-server-world --bin fate-tools \
 && mkdir -p /out \
 && cp target/release/fate-server-activity target/release/fate-server-world target/release/fate-tools /out/

FROM debian:bookworm-slim
RUN apt-get update -q && apt-get install -y -q --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /usr/local/bin/
# The repository's data and assets the servers read at run time.
COPY data /srv/fate/data
WORKDIR /srv/fate
