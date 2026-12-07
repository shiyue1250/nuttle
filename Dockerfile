# Nuttle's MCP server without the desktop window: `nuttle mcp` speaks MCP over stdin/stdout.
# It opens (or creates) a library in $NUTTLE_DIR and serves the same tools as the desktop app's /mcp.
# Inside the container nothing is captured: no proxy, no browser extension, no WeChat.
#   docker build -t nuttle-mcp .
#   docker run -i --rm -v nuttle-data:/data nuttle-mcp
FROM rust:1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev clang cmake pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# Release profile without LTO: the official builds use LTO for size, a container build doesn't need it
ENV CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
RUN cd src-tauri && cargo build --release --locked && cp target/release/nuttle /usr/local/bin/nuttle

FROM debian:bookworm-slim
# The binary links the desktop app's GTK / WebKit libraries even though `nuttle mcp` never opens a window
RUN apt-get update && apt-get install -y --no-install-recommends libwebkit2gtk-4.1-0 libgtk-3-0 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/nuttle /usr/local/bin/nuttle
ENV NUTTLE_DIR=/data
VOLUME /data
ENTRYPOINT ["nuttle", "mcp"]
