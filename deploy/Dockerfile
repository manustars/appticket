# The production images, from the repository root:
#
#   podman build -f deploy/Dockerfile --target core        -t hd-core .
#   podman build -f deploy/Dockerfile --target assistant   -t hd-assistant .
#   podman build -f deploy/Dockerfile --target zabbix      -t hd-zabbix .
#   podman build -f deploy/Dockerfile --target meshcentral -t hd-meshcentral .
#
# They share one Rust build stage, so the image built after the first reuses its work.
#
# Each image is built for amd64 or arm64 (--platform linux/amd64 or linux/arm64; without it, the
# builder's own). The UI and the binaries are built on the builder's own platform, the binaries
# cross-compiled when the image's platform is the other one, so only the last stages run on the
# image's platform: building for the other one needs the builder to emulate it (QEMU) just for
# them.

# The agents' UI, built into /src/web/dist. It is the same for every platform.
FROM --platform=$BUILDPLATFORM docker.io/library/node:24.22.3-trixie-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
# The address of the documentation the UI links to; without it, the one of web/vite.config.ts.
ARG HD_DOCS_URL=
RUN HD_DOCS_URL="$HD_DOCS_URL" npm run build

# The binaries, for the image's platform (TARGETARCH, set by the builder; the builder's own when
# it is not). For the other platform, the Rust target and a C cross-compiler, which ring's C and
# assembly need, are installed, and /src/cross.env names them to cargo. The caches keep
# downloaded crates and build output between builds on the same machine; they are not part of
# any image.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.100.0-slim-trixie AS build
ARG TARGETARCH
# Limits parallel compile jobs on small build machines (empty: one per CPU).
ARG CARGO_BUILD_JOBS=
WORKDIR /src
RUN set -eu \
 && own="$(dpkg --print-architecture)" \
 && arch="${TARGETARCH:-$own}" \
 && case "$arch" in \
      amd64) triple=x86_64-unknown-linux-gnu;  gcc=x86_64-linux-gnu;  package=x86-64-linux-gnu ;; \
      arm64) triple=aarch64-unknown-linux-gnu; gcc=aarch64-linux-gnu; package=aarch64-linux-gnu ;; \
      *) echo "no build for the architecture $arch: amd64 or arm64" >&2; exit 1 ;; \
    esac \
 && echo "export TRIPLE=$triple" > cross.env \
 && if [ "$arch" != "$own" ]; then \
      apt-get update \
      && apt-get install -y --no-install-recommends "gcc-$package" "libc6-dev-$arch-cross" \
      && rm -rf /var/lib/apt/lists/* \
      && rustup target add "$triple" \
      && upper="$(echo "$triple" | tr 'a-z-' 'A-Z_')" \
      && lower="$(echo "$triple" | tr '-' '_')" \
      && { echo "export CARGO_TARGET_${upper}_LINKER=$gcc-gcc"; \
           echo "export CC_${lower}=$gcc-gcc AR_${lower}=$gcc-ar"; } >> cross.env; \
    fi
COPY Cargo.toml Cargo.lock ./
COPY core core
COPY sdk sdk
COPY addons addons
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    . ./cross.env \
 && if [ -n "$CARGO_BUILD_JOBS" ]; then export CARGO_BUILD_JOBS; else unset CARGO_BUILD_JOBS; fi \
 && cargo build --release --locked --target "$TRIPLE" \
      -p hd-core -p hd-assistant -p hd-zabbix -p hd-meshcentral \
 && mkdir -p /out \
 && cp "target/$TRIPLE/release/hd" "target/$TRIPLE/release/hd-assistant" \
      "target/$TRIPLE/release/hd-zabbix" "target/$TRIPLE/release/hd-meshcentral" /out/

# The core: the API, the UI, mail reading and sending. `hd serve` by default; any other `hd`
# command runs the same way (`hd customer add …`, `hd addon add …`).
FROM docker.io/library/debian:13.7-slim AS core
LABEL org.opencontainers.image.title="hd-core" \
      org.opencontainers.image.description="Help desk core: API, agents' UI, mail" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.source="https://github.com/manustars/appticket"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN groupadd --system --gid 10001 hd \
 && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent --no-create-home \
      --shell /usr/sbin/nologin hd
COPY --from=build /out/hd /usr/local/bin/hd
COPY --from=web /src/web/dist /usr/share/hd/web
ENV HD_LISTEN=0.0.0.0:8080 \
    HD_WEB_DIR=/usr/share/hd/web
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["hd"]
CMD ["serve"]

# The Assistant add-on.
FROM docker.io/library/debian:13.7-slim AS assistant
LABEL org.opencontainers.image.title="hd-assistant" \
      org.opencontainers.image.description="Help desk Assistant add-on: proposals from a language model" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.source="https://github.com/manustars/appticket"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN groupadd --system --gid 10001 hd \
 && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent --no-create-home \
      --shell /usr/sbin/nologin hd
COPY --from=build /out/hd-assistant /usr/local/bin/hd-assistant
ENV HD_ASSISTANT_LISTEN=0.0.0.0:8090
USER 10001:10001
EXPOSE 8090
ENTRYPOINT ["hd-assistant"]

# The Zabbix add-on. Its configuration file is named by HD_ZABBIX_CONFIG, which the chart and the
# Compose install mount; addon.listen there is 0.0.0.0:8091 in a container.
FROM docker.io/library/debian:13.7-slim AS zabbix
LABEL org.opencontainers.image.title="hd-zabbix" \
      org.opencontainers.image.description="Help desk Zabbix add-on: hosts as assets, tickets from alerts by rules" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.source="https://github.com/manustars/appticket"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN groupadd --system --gid 10001 hd \
 && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent --no-create-home \
      --shell /usr/sbin/nologin hd
COPY --from=build /out/hd-zabbix /usr/local/bin/hd-zabbix
ENV HD_ZABBIX_CONFIG=/etc/hd/zabbix.toml
USER 10001:10001
EXPOSE 8091
ENTRYPOINT ["hd-zabbix"]

# The MeshCentral add-on. Its configuration file is named by HD_MESHCENTRAL_CONFIG, which the chart
# and the Compose install mount; addon.listen there is 0.0.0.0:8092 in a container.
FROM docker.io/library/debian:13.7-slim AS meshcentral
LABEL org.opencontainers.image.title="hd-meshcentral" \
      org.opencontainers.image.description="Help desk MeshCentral add-on: devices as assets, links to reach them remotely" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.source="https://github.com/manustars/appticket"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN groupadd --system --gid 10001 hd \
 && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent --no-create-home \
      --shell /usr/sbin/nologin hd
COPY --from=build /out/hd-meshcentral /usr/local/bin/hd-meshcentral
ENV HD_MESHCENTRAL_CONFIG=/etc/hd/meshcentral.toml
USER 10001:10001
EXPOSE 8092
ENTRYPOINT ["hd-meshcentral"]
