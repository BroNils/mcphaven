# Three images: `haven` is the gateway with its dashboard, `runner` starts local servers and brings Node.js and uv along,
# `browser` is the browser that the dashboard shows for their logins.

FROM --platform=$BUILDPLATFORM node:26-alpine AS web
WORKDIR /web
RUN npm install --global pnpm@10.33.0
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web .
RUN pnpm build

FROM rust:1.100-alpine AS build
RUN apk add --no-cache build-base cmake
WORKDIR /src
# Dependencies change rarely, so they get a layer of their own.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src web/dist && echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --release --locked && rm -r src
COPY src src
COPY --from=web /web/dist web/dist
RUN touch src/main.rs src/lib.rs && cargo build --release --locked && mkdir /data

FROM gcr.io/distroless/static-debian13:nonroot AS haven
COPY --from=build /src/target/release/mcphaven /mcphaven
COPY --from=build --chown=nonroot:nonroot /data /data
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["/mcphaven", "healthcheck", "http://127.0.0.1:8080/healthz"]
ENTRYPOINT ["/mcphaven"]
CMD ["serve"]

# What the runner and the browser have in common, so that Chromium is downloaded and kept once.
FROM node:26-trixie-slim AS chromium
RUN apt-get update && apt-get install --yes --no-install-recommends ca-certificates chromium fonts-liberation fonts-noto-core \
  && rm -rf /var/lib/apt/lists/*

FROM chromium AS runner
RUN apt-get update && apt-get install --yes --no-install-recommends git nftables python3 && rm -rf /var/lib/apt/lists/*
COPY --from=ghcr.io/astral-sh/uv:0.14.0 /uv /uvx /usr/local/bin/
COPY deploy/chrome /opt/google/chrome/chrome
COPY --from=build /src/target/release/mcphaven /usr/local/bin/mcphaven
# Programs that want to open a browser reach the dashboard instead.
RUN ln -s mcphaven /usr/local/bin/xdg-open && mkdir /programs
VOLUME /programs
ENV npm_config_update_notifier=false npm_config_fund=false npm_config_audit=false
# Servers that use a browser take the one that is here. Every client has its own, so they must not share a profile.
ENV PLAYWRIGHT_MCP_ISOLATED=true PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=true \
  PUPPETEER_EXECUTABLE_PATH=/opt/google/chrome/chrome PUPPETEER_SKIP_DOWNLOAD=true
# Root, because it gives every program a user of its own and keeps those users out of the local network. No program runs
# as root.
WORKDIR /programs
EXPOSE 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["mcphaven", "healthcheck", "http://127.0.0.1:8081/healthz"]
ENTRYPOINT ["mcphaven"]
CMD ["runner"]

FROM chromium AS browser
RUN useradd --create-home browser
COPY --from=build /src/target/release/mcphaven /usr/local/bin/mcphaven
USER browser
EXPOSE 8082
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["mcphaven", "healthcheck", "http://127.0.0.1:8082/healthz"]
ENTRYPOINT ["mcphaven"]
CMD ["browser"]
