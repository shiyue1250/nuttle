# Nuttle's MCP server without the desktop window: `nuttle mcp` speaks MCP over stdin/stdout.
# It opens (or creates) a library in $NUTTLE_DIR and serves the same tools as the desktop app's /mcp.
# Inside the container nothing is captured: no proxy, no browser extension, no WeChat.
#   docker build -t nuttle-mcp .
#   docker run -i --rm -v nuttle-data:/data nuttle-mcp
FROM rust:1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends clang cmake pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# Without the default `gui` feature: no window, tray or updater, so nothing links GTK / WebKit.
# Release profile without LTO: the official builds use LTO for size, a container build doesn't need it
ENV CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
RUN cd src-tauri && cargo build --release --locked --no-default-features --features team,enterprise,phone \
    && cp target/release/nuttle /usr/local/bin/nuttle

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/nuttle /usr/local/bin/nuttle
ENV NUTTLE_DIR=/data
VOLUME /data
ENTRYPOINT ["nuttle", "mcp"]
