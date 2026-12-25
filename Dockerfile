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
# 10) must stay below that timeout. The Server is PID 1 and gets the default stop
# signal (SIGTERM, no STOPSIGNAL); it stops cloudflared with SIGTERM and waits for
# it within that same grace, so the one stop timeout covers both.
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
# The pinned cloudflared release (see the cloudflared fetch stages below).
ARG CLOUDFLARED_VERSION=2026.12.0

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
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    version="$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;q}' Cargo.lock)" \
 && cargo install --locked wasm-bindgen-cli --version "$version"
COPY web/package.json web/package-lock.json web/.npmrc ./web/
RUN --mount=type=cache,target=/root/.npm \
    cd web && npm ci
COPY crates ./crates
COPY scripts/build-wasm.sh ./scripts/build-wasm.sh
COPY web ./web
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cd web && npm run build

# build-base: the musl cross toolchain, the sources and the web bundle. `build`
# compiles the Server image's binary on it; `build-musl` (the artifacts target)
# compiles the exported one.
FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS build-base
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

FROM build-base AS build
ARG TARGETARCH
# The commit shown by `locate64 --version` (crates/locate64-cli/build.rs). The
# build context has no .git, so pass it in; empty or absent behaves as before.
ARG LOCATE64_COMMIT
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    case "$TARGETARCH" in \
      amd64) triple=x86_64-unknown-linux-musl ;; \
      arm64) triple=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && cargo zigbuild --release --locked -p locate64-cli --target "$triple" \
 && install -D "target/$triple/release/locate64" /out/locate64 \
 && mkdir /out-config

# --- Container builds without a local toolchain (scripts/build-in-container.*) ---
# Pick these only with --target; the last stage below stays the default.
#   docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=dist/container .
#   docker buildx build --platform linux/amd64 --target test .
# Each has its own Cargo target cache, so the musl, glibc and test builds do not
# overwrite one another (and the image build above keeps its own).

# The static musl locate64 (x86_64), with its own target cache.
FROM build-base AS build-musl
ARG LOCATE64_COMMIT
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=locate64-target-musl,target=/src/target \
    cargo zigbuild --release --locked -p locate64-cli --target x86_64-unknown-linux-musl \
 && install -D target/x86_64-unknown-linux-musl/release/locate64 /out/locate64

# locate64-gui against glibc 2.36 (bookworm). fontconfig, X11 and Wayland are
# loaded at run time, so no -dev packages are needed.
FROM rust:1.100.0-bookworm AS build-gui
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# The window icon, which ui/*.slint embeds at compile time.
COPY packaging/linux/locate64.svg ./packaging/linux/locate64.svg
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=locate64-target-gnu,target=/src/target \
    cargo build --release --locked -p locate64-gui \
 && install -D target/release/locate64-gui /out/locate64-gui

# The Linux GUI packages: the tarball, the AppImage and the Flatpak bundle, all from
# scripts/package-linux-gui.sh (the release workflow's gui-linux job runs the same
# script). It repackages the two binaries built above, so nothing is compiled here and
# editing a packaging file never rebuilds the cargo stages. The version is
# LOCATE64_VERSION, else 0.0.0-<LOCATE64_COMMIT>, as in build-installer.
# appimagetool and the type2 runtime are the pinned ones of release.yml (gui-linux):
# keep the URLs and checksums in sync with it. APPIMAGE_EXTRACT_AND_RUN=1 (set by the
# script) means no FUSE is needed. flatpak is only used for build-export
# and build-bundle: no runtime, SDK or sandbox is needed. appimagetool needs
# desktop-file-validate (desktop-file-utils).
FROM rust:1.100.0-bookworm AS package-linux
ARG LOCATE64_COMMIT
ARG LOCATE64_VERSION
RUN apt-get update \
 && apt-get install -y --no-install-recommends flatpak=1.14.10-* desktop-file-utils \
 && rm -rf /var/lib/apt/lists/*
ADD --checksum=sha256:46fdd785094c7f6e545b61afcfb0f3d98d8eab243f644b4b17698c01d06083d1 --chmod=0755 \
    https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-x86_64.AppImage /opt/appimagetool
ADD --checksum=sha256:617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46 --chmod=0644 \
    https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64 /opt/runtime-x86_64
WORKDIR /src
COPY --from=build-musl /out/locate64 /bin-in/locate64
COPY --from=build-gui /out/locate64-gui /bin-in/locate64-gui
COPY scripts/package-linux-gui.sh ./scripts/package-linux-gui.sh
COPY packaging/icons ./packaging/icons
COPY packaging/linux ./packaging/linux
RUN version="${LOCATE64_VERSION:-0.0.0-${LOCATE64_COMMIT:-unknown}}" \
 && APPIMAGETOOL=/opt/appimagetool APPIMAGE_RUNTIME=/opt/runtime-x86_64 \
    scripts/package-linux-gui.sh /bin-in "$version" /out

FROM scratch AS artifacts
COPY --from=build-musl /out/locate64 /locate64
COPY --from=build-gui /out/locate64-gui /locate64-gui
COPY --from=package-linux /out/ /

# --- Windows executables (x86_64-pc-windows-msvc), cross-built with cargo-xwin ---
#   docker buildx build --platform linux/amd64 --target artifacts-windows --output type=local,dest=dist/container .
# Same target as the release (so the GUI gets its icon, see crates/locate64-gui/build.rs)
# and the static CRT (-C target-feature=+crt-static, as in .github/workflows/release.yml),
# so the programs need no VC++ redistributable. clang-cl and lld-link do the compiling
# and linking. Pinned: cargo-xwin 0.25.0 (xwin 0.10.0 inside it), MSVC CRT
# 14.44.17.14, Windows SDK 10.0.26100 (the ARGs below), LLVM 14.0.6 from
# bookworm's apt (clang, lld, llvm), cmake, nasm and ninja for aws-lc-sys. Local builds only:
# the .exe files are not published (releases build on windows-latest).
# MICROSOFT LICENCE: `xwin` downloads the Visual C++ CRT and the Windows SDK from
# Microsoft and accepts their licence terms (https://go.microsoft.com/fwlink/?LinkId=2086102
# and the Visual Studio licence) on your behalf. By building this target you agree to them.
# The download is its own layer (windows-xwin), so it is not repeated on later builds.
FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS windows-tools
# ninja-build: cargo-xwin defaults CMAKE_GENERATOR to Ninja (for aws-lc-sys).
ENV XWIN_CACHE_DIR=/xwin \
    XWIN_ARCH=x86_64 \
    XWIN_VERSION=17
RUN apt-get update \
 && apt-get install -y --no-install-recommends clang lld llvm cmake nasm ninja-build \
 && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-pc-windows-msvc \
 && cargo install --locked cargo-xwin@0.25.0

FROM windows-tools AS windows-xwin
ARG XWIN_CRT_VERSION_PIN=14.44.17.14
ARG XWIN_SDK_VERSION_PIN=10.0.26100
ENV XWIN_CRT_VERSION=$XWIN_CRT_VERSION_PIN \
    XWIN_SDK_VERSION=$XWIN_SDK_VERSION_PIN
RUN cargo xwin cache xwin

FROM windows-tools AS build-windows
ARG LOCATE64_COMMIT
ENV RUSTFLAGS="-C target-feature=+crt-static"
COPY --from=windows-xwin /xwin /xwin
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=web /src/web/dist ./web/dist
# build.rs embeds the icon; ui/*.slint embeds the SVG icon.
COPY packaging/icons ./packaging/icons
COPY packaging/linux/locate64.svg ./packaging/linux/locate64.svg
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=locate64-target-msvc,target=/src/target \
    cargo xwin build --release --locked --target x86_64-pc-windows-msvc -p locate64-cli -p locate64-gui \
 && install -D target/x86_64-pc-windows-msvc/release/locate64.exe /out/locate64.exe \
 && install -D target/x86_64-pc-windows-msvc/release/locate64-gui.exe /out/locate64-gui.exe

# The unsigned per-user installer (packaging/windows/locate64.nsi), built with makensis
# from bookworm's nsis package (3.08), which runs natively: no Wine. Its own stage on the
# plain Rust image, so the cached windows-tools and windows-xwin layers (cargo-xwin,
# the CRT/SDK download) stay apart from it and are not invalidated by installer changes. The version is LOCATE64_VERSION, else 0.0.0-<LOCATE64_COMMIT>; the file name is
# locate64-gui-<version>-x86_64-setup.exe, as in the release.
FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS build-installer
ARG LOCATE64_COMMIT
ARG LOCATE64_VERSION
RUN apt-get update \
 && apt-get install -y --no-install-recommends nsis=3.08-* \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY scripts/build-windows-installer.sh ./scripts/build-windows-installer.sh
COPY packaging/windows ./packaging/windows
COPY packaging/icons ./packaging/icons
COPY --from=build-windows /out /bin-in
RUN version="${LOCATE64_VERSION:-0.0.0-${LOCATE64_COMMIT:-unknown}}" \
 && scripts/build-windows-installer.sh /bin-in "$version" /out

FROM scratch AS artifacts-windows
COPY --from=build-windows /out/locate64.exe /locate64.exe
COPY --from=build-windows /out/locate64-gui.exe /locate64-gui.exe
COPY --from=build-installer /out/ /

# The test suites, on the `web` stage (Node, jq, wasm-bindgen, the built bundle,
# node_modules). Not run here: the headless-browser web tests (no Chromium), fmt,
# clippy and the Windows-only tests.
FROM web AS test-run
RUN rustup target add wasm32-wasip1 \
 && apt-get update \
 && apt-get install -y --no-install-recommends xvfb xauth \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 1000 tester
COPY . .
RUN cd web && npm test
# The cargo suites run as an ordinary user: `locate64 serve` as root drops to
# `nobody`, which breaks the tests that start a Server on a temp directory.
USER tester
ENV CARGO_HOME=/home/tester/.cargo \
    LOCATE64_REQUIRE_CLIPBOARD=1
RUN --mount=type=cache,target=/home/tester/.cargo/registry,uid=1000 \
    --mount=type=cache,id=locate64-target-test,target=/src/target,uid=1000 \
    xvfb-run -a cargo test --workspace --locked \
 && cargo test --locked -p locate64-core --no-default-features \
 && cargo test --locked -p locate64-core --no-default-features --target wasm32-wasip1
USER root
RUN touch /passed

# An empty image carrying a marker: building it proves the suites passed.
FROM scratch AS test
COPY --from=test-run /passed /passed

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

# cloudflared for the Tunnel (both variants): one stage per architecture, because a
# checksum is per file; the one for TARGETARCH is chosen below. The Server finds it
# on PATH (/usr/local/bin) and runs it as a child; it needs no listening port of its
# own in the image (it only connects out), so nothing but 26464 is EXPOSEd. The
# release is pinned by SHA-256 from its release notes
# (https://github.com/cloudflare/cloudflared/releases); the licence file is pinned
# too. Cloudflare supports a release for one year, so raise the pin with each
# locate64 release (docs/deployment.md, Releases). To update, change exactly
# CLOUDFLARED_VERSION (top of this file), the two binary checksums and the licence
# checksum below; the URLs and the SOURCE lines follow the variable.
FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS cloudflared-fetch-amd64
ARG CLOUDFLARED_VERSION
ADD --checksum=sha256:55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef --chmod=0755 \
    https://github.com/cloudflare/cloudflared/releases/download/${CLOUDFLARED_VERSION}/cloudflared-linux-amd64 /out/cloudflared
ADD --checksum=sha256:58d1e17ffe5109a7ae296caafcadfdbe6a7d176f0bc4ab01e12a689b0499d8bd --chmod=0644 \
    https://raw.githubusercontent.com/cloudflare/cloudflared/${CLOUDFLARED_VERSION}/LICENSE /out/LICENSE
RUN printf '%s\n' \
    "cloudflared: Cloudflare release $CLOUDFLARED_VERSION (linux-amd64)" \
    "build:  https://github.com/cloudflare/cloudflared/releases/tag/$CLOUDFLARED_VERSION" \
    "source: https://github.com/cloudflare/cloudflared/tree/$CLOUDFLARED_VERSION (tag $CLOUDFLARED_VERSION)" \
    'licence: Apache-2.0, see LICENSE' > /out/SOURCE

FROM --platform=$BUILDPLATFORM rust:1.100.0-bookworm AS cloudflared-fetch-arm64
ARG CLOUDFLARED_VERSION
ADD --checksum=sha256:113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373 --chmod=0755 \
    https://github.com/cloudflare/cloudflared/releases/download/${CLOUDFLARED_VERSION}/cloudflared-linux-arm64 /out/cloudflared
ADD --checksum=sha256:58d1e17ffe5109a7ae296caafcadfdbe6a7d176f0bc4ab01e12a689b0499d8bd --chmod=0644 \
    https://raw.githubusercontent.com/cloudflare/cloudflared/${CLOUDFLARED_VERSION}/LICENSE /out/LICENSE
RUN printf '%s\n' \
    "cloudflared: Cloudflare release $CLOUDFLARED_VERSION (linux-arm64)" \
    "build:  https://github.com/cloudflare/cloudflared/releases/tag/$CLOUDFLARED_VERSION" \
    "source: https://github.com/cloudflare/cloudflared/tree/$CLOUDFLARED_VERSION (tag $CLOUDFLARED_VERSION)" \
    'licence: Apache-2.0, see LICENSE' > /out/SOURCE

FROM cloudflared-fetch-${TARGETARCH} AS cloudflared-fetch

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
COPY --from=cloudflared-fetch /out/cloudflared /usr/local/bin/cloudflared
COPY --from=cloudflared-fetch /out/LICENSE /out/SOURCE /usr/share/doc/cloudflared/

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
COPY --from=cloudflared-fetch /out/cloudflared /usr/local/bin/cloudflared
COPY --from=cloudflared-fetch /out/LICENSE /out/SOURCE /usr/share/doc/cloudflared/
COPY --from=ffmpeg-fetch /out/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=ffmpeg-fetch /out/LICENSE.txt /out/SOURCE /usr/share/doc/ffmpeg/

# The last stage is the default target: the plain image.
FROM runtime
