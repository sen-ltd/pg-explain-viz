# syntax=docker/dockerfile:1.6

# ---------- Builder ----------
FROM rust:1.90-alpine AS builder

RUN apk add --no-cache musl-dev

WORKDIR /build

# Cache deps: manifests first.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && \
    echo 'fn main(){}' > src/main.rs && \
    echo '' > src/lib.rs && \
    cargo build --release && \
    rm -rf src

COPY src ./src
COPY tests ./tests

RUN touch src/main.rs src/lib.rs && \
    cargo build --release && \
    cargo test --release

# ---------- Runtime ----------
FROM alpine:3.20

RUN adduser -D -u 1000 pgv

USER pgv
WORKDIR /home/pgv

COPY --from=builder /build/target/release/pg-explain-viz /usr/local/bin/pg-explain-viz

ENTRYPOINT ["/usr/local/bin/pg-explain-viz"]
