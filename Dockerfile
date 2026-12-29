FROM rust:1.100-bookworm AS build

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY crates ./crates

RUN cargo build --release --locked -p poc-mtproto

FROM debian:bookworm-slim AS runtime

RUN useradd --create-home --uid 10001 userbot

WORKDIR /home/userbot

COPY --from=build /app/target/release/poc-mtproto /usr/local/bin/poc-mtproto

USER userbot

ENTRYPOINT ["poc-mtproto"]
CMD ["--help"]
