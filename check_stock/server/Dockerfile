# check_stock web server: the React UI (built with Node) embedded in the Rust
# server binary, in a small runtime image.
#
# Build from the repository root (the server needs mtg_common/):
#   docker build -f check_stock/server/Dockerfile -t check_stock_server .
#
# Needs BuildKit (the default since Docker 23; before: DOCKER_BUILDKIT=1).
# Only then is Dockerfile.dockerignore next to this file used: it lets in the
# source code and nothing else (no databases, inventory exports or dev-data).
# The legacy builder uses the root .dockerignore, which leaves check_stock/
# out, so the build fails instead of copying data.
#
# Run: one volume for /data (database, backups, caches); behind Caddy for
# HTTPS (the login cookie needs it). First start: `import-desktop` or
# `serve --create-empty`, then `create-admin` (see server/README.md).

# ── 1. The web UI ──────────────────────────────────────────────────────────
FROM node:24-bookworm-slim AS web
WORKDIR /src/check_stock/web
COPY check_stock/web/package.json check_stock/web/package-lock.json check_stock/web/.npmrc ./
RUN npm ci --no-fund --no-audit
COPY check_stock/web/ ./
RUN npm run build

# ── 2. The server, with the UI built in ────────────────────────────────────
FROM rust:1.97-slim-bookworm AS server
WORKDIR /src
COPY mtg_common mtg_common
COPY check_stock check_stock
COPY --from=web /src/check_stock/web/dist check_stock/web/dist
WORKDIR /src/check_stock
RUN cargo build --release --locked -p check_stock_server

# ── 3. Runtime ─────────────────────────────────────────────────────────────
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
# A fixed, unprivileged user; it owns /data (named volumes take that over,
# a host folder needs `chown 10001:10001`).
RUN groupadd --system --gid 10001 check_stock \
    && useradd --system --uid 10001 --gid check_stock --no-create-home \
        --home-dir /nonexistent --shell /usr/sbin/nologin check_stock \
    && mkdir /data && chown check_stock:check_stock /data
COPY --from=server /src/check_stock/target/release/check_stock_server /usr/local/bin/check_stock_server

# Inside the container the server listens on all of the container's
# interfaces; what compose publishes (nothing, Caddy in front) decides who
# reaches it. "Today" follows TZ.
ENV CHECK_STOCK_DATA_DIR=/data \
    CHECK_STOCK_BIND=0.0.0.0:8080 \
    TZ=Europe/Berlin
USER check_stock
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --retries=3 \
    CMD ["check_stock_server", "health"]
ENTRYPOINT ["check_stock_server"]
CMD ["serve"]
