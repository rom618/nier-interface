FROM rust:1.100.0-trixie AS server
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY mods ./mods
RUN cargo build --release --locked -p nier

FROM node:24.22.3-trixie-slim AS web
WORKDIR /app/client
COPY client/package.json client/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY client ./
RUN npm run build

FROM debian:trixie-20261104-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /app/target/release/nier /app/nier
COPY --from=web /app/client/dist /app/web
ENV HOME=/tmp \
    NIER_HTTP=0.0.0.0:7340 \
    NIER_DB=/srv/nier-mirror/nier.db \
    NIER_TOPICS=/srv/nier-mirror/topics \
    NIER_WEB_DIR=/app/web
USER 1000:1000
EXPOSE 7340
ENTRYPOINT ["/app/nier", "serve", "--mirror"]
