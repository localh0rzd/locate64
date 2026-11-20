# syntax=docker/dockerfile:1
#
# locate64 Server image. The build stage always runs on the builder's own
# architecture and cross-compiles to a static musl binary for the requested
# platform with zig as the C cross-compiler, so no emulation is involved:
#   docker buildx build --platform linux/amd64,linux/arm64 .
#
# Running: mount Roots read-only under /data/..., keep /config on a volume, and
# give the container a stop timeout of at least 30 seconds so that a shutdown
# can finish in-progress requests and Updates (`docker stop -t 30`,
# `stop_grace_period: 30s` in compose). LOCATE64_SHUTDOWN_GRACE_SECONDS (default
# 10) must stay below that timeout.

FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS build
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3-pip \
 && pip3 install --break-system-packages ziglang==0.17.1 \
 && cargo install --locked cargo-zigbuild@0.24.1 \
 && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    case "$TARGETARCH" in \
      amd64) triple=x86_64-unknown-linux-musl ;; \
      arm64) triple=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && cargo zigbuild --release --locked -p locate64-cli --target "$triple" \
 && install -D "target/$triple/release/locate64" /out/locate64 \
 && mkdir /out-config

FROM gcr.io/distroless/static:nonroot
COPY --from=build /out/locate64 /usr/local/bin/locate64
# /config holds the Server's SQLite state, Indexes and caches; a named volume
# or bind mount there survives restarts. Created owned by nonroot (65532).
COPY --from=build --chown=65532:65532 /out-config /config
VOLUME /config

# Behind a reverse proxy that terminates TLS; set LOCATE64_BASE_PATH to host
# under a subpath. Mount Roots read-only under /data/... .
ENV LOCATE64_TLS=off \
    LOCATE64_TRUSTED_PROXIES=172.16.0.0/12 \
    LOCATE64_DATA_DIR=/config \
    LOCATE64_BIND=0.0.0.0:8080
EXPOSE 8080
USER nonroot
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/locate64", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/locate64"]
CMD ["serve"]
