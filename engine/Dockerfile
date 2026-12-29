# syntax=docker/dockerfile:1
# Local prototype image for the FactoryBoy engine (Rust API + C++ engine).
# Not a production/pilot deployment image: local prototype bearer-token auth
# only, synthetic data only.

FROM rust:1.101.0-bookworm AS builder

# g++ compiles the C++ transition engine; cmake/make/gcc build aws-lc-sys
# pulled in transitively by MongoDB's pure-Rust TLS stack.
RUN apt-get update \
    && apt-get install -y --no-install-recommends g++ cmake make \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build/engine

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY native ./native
COPY migrations ./migrations

RUN cargo build --release --locked --bin factoryboy-api

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 factoryboy \
    && useradd --system --uid 10001 --gid factoryboy --no-create-home --home-dir /app --shell /usr/sbin/nologin factoryboy

WORKDIR /app

COPY --from=builder /build/engine/target/release/factoryboy-api /app/factoryboy-api

USER factoryboy

EXPOSE 8080

ENTRYPOINT ["/app/factoryboy-api"]
