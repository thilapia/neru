FROM rust:1.100.1-bookworm AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --locked --release -p neru-server

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends libjemalloc2 \
    && rm -rf /var/lib/apt/lists/*

ENV LD_PRELOAD=libjemalloc.so.2 \
    MALLOC_CONF=narenas:4

COPY --from=build /src/target/release/neru-server /usr/local/bin/neru-server

WORKDIR /etc/neru

USER 65534:65534

EXPOSE 6379/tcp

# Neru drains active connections on Ctrl+C.
STOPSIGNAL SIGINT

ENTRYPOINT ["/usr/local/bin/neru-server"]
