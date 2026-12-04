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
#
# Two variants share one build. The default (last) target is the plain image;
#   docker buildx build --target ffmpeg .
# adds ffmpeg at /usr/local/bin/ffmpeg (tagged -ffmpeg when published), which the
# Server finds on PATH and uses for video thumbnails. The Server needs no ffprobe,
# so only ffmpeg is installed. This ffmpeg has its codec libraries linked
# statically but glibc dynamically (no static glibc/musl build with a stable
# download URL exists), so the -ffmpeg variant runs on distroless/cc-debian12
# (glibc, still no shell or package manager) instead of distroless/static; the
# locate64 binary itself stays the same static musl one.
# The ffmpeg is BtbN/FFmpeg-Builds' LGPL build of the FFmpeg 8.1 release
# branch (n8.1.3-27-g8dca1586f4), amd64 and arm64, taken from the GitHub release
# `autobuild-2026-10-31-12-59` (a month-end autobuild, which BtbN keeps; the
# daily ones are pruned after about two weeks) and verified by SHA-256 from
# `ADD --checksum`. It is LGPLv2.1+ (no GPL-only components), and the Server only
# runs it as a separate subprocess. To update, change the tag, file names and
# checksums together (the checksums are GitHub's asset digests for the release).
# Source and licence: https://github.com/BtbN/FFmpeg-Builds and
# https://ffmpeg.org/legal.html; the licence text is copied into the image.

ARG TARGETARCH

# The web app (web/): Svelte + Vite, with the search-window model compiled to
# WebAssembly. It needs Node (copied from the node image, which keeps the apt
# layer out), the wasm32 target and the wasm-bindgen CLI at the version in
# Cargo.lock. The result is web/dist, which the Server embeds.
FROM --platform=$BUILDPLATFORM node:26-bookworm-slim AS node

FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS web
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
# jq (or python3) is what scripts/build-wasm.sh reads `cargo metadata` with.
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && rustup target add wasm32-unknown-unknown \
 && apt-get update \
 && apt-get install -y --no-install-recommends jq \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
# Keep in sync with the same step in .github/workflows/release.yml (web job).
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    version="$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;q}' Cargo.lock)" \
 && cargo install --locked wasm-bindgen-cli --version "$version"
COPY web/package.json web/package-lock.json web/.npmrc ./web/
RUN --mount=type=cache,target=/root/.npm \
    cd web && npm ci
COPY crates ./crates
COPY scripts/build-wasm.sh ./scripts/build-wasm.sh
COPY web ./web
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cd web && npm run build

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
# web/dist (the built web app, see web/README.md) is embedded in the binary.
COPY --from=web /src/web/dist ./web/dist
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

# ffmpeg for the -ffmpeg variant (static codec libraries, dynamic glibc): one stage
# per architecture, because a checksum is per file; the one for TARGETARCH is chosen below.
FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS ffmpeg-fetch-amd64
ADD --checksum=sha256:a64f3171e6ad1f7d358d28890a907ee478c331d1177ec696a93418f79ac3f1f3 \
    https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-10-31-12-59/ffmpeg-n8.1.3-27-g8dca1586f4-linux64-lgpl-8.1.tar.xz /tmp/ffmpeg.tar.xz
RUN mkdir /out && tar -xJf /tmp/ffmpeg.tar.xz -C /out --strip-components=1 --wildcards '*/bin/ffmpeg' '*/LICENSE.txt' \
 && printf '%s\n' \
    'ffmpeg: BtbN/FFmpeg-Builds LGPL build of FFmpeg commit n8.1.3-27-g8dca1586f4 (8.1 branch)' \
    'build:  https://github.com/BtbN/FFmpeg-Builds/releases/tag/autobuild-2026-10-31-12-59' \
    'source: https://github.com/FFmpeg/FFmpeg/tree/n8.1.3 (tag n8.1.3, plus the commits up to 8dca1586f4)' \
    '        https://ffmpeg.org/download.html' \
    'licence: LGPLv2.1 or later, see LICENSE.txt' > /out/SOURCE

FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS ffmpeg-fetch-arm64
ADD --checksum=sha256:2ea30086a637e3f0ad0f49a1b38db34121422b85e93cc82df2e01d9ee5200809 \
    https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-10-31-12-59/ffmpeg-n8.1.3-27-g8dca1586f4-linuxarm64-lgpl-8.1.tar.xz /tmp/ffmpeg.tar.xz
RUN mkdir /out && tar -xJf /tmp/ffmpeg.tar.xz -C /out --strip-components=1 --wildcards '*/bin/ffmpeg' '*/LICENSE.txt' \
 && printf '%s\n' \
    'ffmpeg: BtbN/FFmpeg-Builds LGPL build of FFmpeg commit n8.1.3-27-g8dca1586f4 (8.1 branch)' \
    'build:  https://github.com/BtbN/FFmpeg-Builds/releases/tag/autobuild-2026-10-31-12-59' \
    'source: https://github.com/FFmpeg/FFmpeg/tree/n8.1.3 (tag n8.1.3, plus the commits up to 8dca1586f4)' \
    '        https://ffmpeg.org/download.html' \
    'licence: LGPLv2.1 or later, see LICENSE.txt' > /out/SOURCE

FROM ffmpeg-fetch-${TARGETARCH} AS ffmpeg-fetch

# Keep in sync with the ffmpeg stage below (same settings, different base).
FROM gcr.io/distroless/static:nonroot AS runtime
COPY --from=build /out/locate64 /usr/local/bin/locate64
# /config holds the Server's SQLite state, Indexes and caches; a named volume
# or bind mount there survives restarts. Created owned by nonroot (65532).
COPY --from=build --chown=65532:65532 /out-config /config
VOLUME /config

# The image starts as root so that `serve` can honour PUID/PGID (there is no
# shell for an entrypoint script). With PUID and PGID set it fixes the ownership
# of /config if needed and drops to that user and group before opening any Root
# or listening. With neither set it drops to the distroless `nonroot` user
# (65532) without changing any ownership. `docker run --user ...` skips the
# drop entirely.
# HEALTHCHECK and `docker exec` therefore run as root; that is by design, the
# healthcheck only makes a local HTTP request.
# (The :nonroot base sets USER 65532, so root is requested explicitly.)
USER 0:0

# Behind a reverse proxy that terminates TLS; set LOCATE64_BASE_PATH to host
# under a subpath. Mount Roots read-only under /data/... .
ENV LOCATE64_TLS=off \
    LOCATE64_TRUSTED_PROXIES=172.16.0.0/12 \
    LOCATE64_DATA_DIR=/config \
    LOCATE64_BIND=0.0.0.0:26464
EXPOSE 26464
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/locate64", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/locate64"]
CMD ["serve"]

# The -ffmpeg variant: the same as the runtime stage above (keep them in sync) on
# distroless/cc-debian12 (glibc, which ffmpeg needs), plus ffmpeg.
FROM gcr.io/distroless/cc-debian12:nonroot AS ffmpeg
COPY --from=build /out/locate64 /usr/local/bin/locate64
# /config holds the Server's SQLite state, Indexes and caches; a named volume
# or bind mount there survives restarts. Created owned by nonroot (65532).
COPY --from=build --chown=65532:65532 /out-config /config
VOLUME /config

# The image starts as root so that `serve` can honour PUID/PGID (there is no
# shell for an entrypoint script). With PUID and PGID set it fixes the ownership
# of /config if needed and drops to that user and group before opening any Root
# or listening. With neither set it drops to the distroless `nonroot` user
# (65532) without changing any ownership. `docker run --user ...` skips the
# drop entirely.
# HEALTHCHECK and `docker exec` therefore run as root; that is by design, the
# healthcheck only makes a local HTTP request.
# (The :nonroot base sets USER 65532, so root is requested explicitly.)
USER 0:0

# Behind a reverse proxy that terminates TLS; set LOCATE64_BASE_PATH to host
# under a subpath. Mount Roots read-only under /data/... .
ENV LOCATE64_TLS=off \
    LOCATE64_TRUSTED_PROXIES=172.16.0.0/12 \
    LOCATE64_DATA_DIR=/config \
    LOCATE64_BIND=0.0.0.0:26464
EXPOSE 26464
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/locate64", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/locate64"]
CMD ["serve"]
COPY --from=ffmpeg-fetch /out/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=ffmpeg-fetch /out/LICENSE.txt /out/SOURCE /usr/share/doc/ffmpeg/

# The last stage is the default target: the plain image.
FROM runtime
