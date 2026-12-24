# Server image. Migrations are embedded in the binary and run when it starts.
# Build and runtime use the same Debian release, so that glibc and OpenSSL match.
FROM rust:1.91-trixie AS build
WORKDIR /src

# rust-toolchain.toml decides the compiler, not the base image.
COPY rust-toolchain.toml ./
RUN rustup toolchain install

# Dependencies in their own layer: rebuilt only when Cargo.toml or Cargo.lock change.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked && rm -r src

COPY migrations ./migrations
COPY src ./src
# Newer than the placeholders above, so that cargo rebuilds them.
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libssl3t64 tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 app
COPY --from=build /src/target/release/backend /usr/local/bin/backend
USER app
EXPOSE 3000
# tini passes the stop signal on; without it every stop waits for the 10 s timeout.
ENTRYPOINT ["tini", "--"]
CMD ["backend"]
