# Build:  docker build -t book-sharing-discord-bot .
# Run:    docker run -d --name book-sharing-bot --restart unless-stopped \
#           --env-file .env -e BOOK_SHARING_URL=http://host.docker.internal:47130 \
#           -e STATE_FILE=/data/state.json -v book-sharing-bot:/data book-sharing-discord-bot
FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/discord-bot /usr/local/bin/discord-bot
WORKDIR /data
CMD ["discord-bot"]
