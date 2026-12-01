#!/usr/bin/env bash
# Checks that the four images built for one platform hold binaries for that platform and that
# they run there: the core, the Assistant, the Zabbix add-on and the MeshCentral add-on, as
# deploy/Dockerfile builds them, cross-compiling the binaries when the platform is not the
# builder's own. For each image:
#
#   1. the image says it is for that architecture;
#   2. its binary, copied out of it, is an ELF executable for that architecture (an image built
#      for arm64 could otherwise hold an amd64 binary, which an amd64 machine would run anyway);
#   3. the binary runs in it (emulated, on a machine of another architecture): the core prints
#      its API specification, the Zabbix and MeshCentral add-ons their version, and the
#      Assistant, which reads its settings first, the error that names one it lacks.
#
# Usage:
#   bash scripts/test-image-arch.sh ARCH
#
# ARCH is amd64 or arm64. The images are the local Docker's hd-core:ARCH, hd-assistant:ARCH,
# hd-zabbix:ARCH and hd-meshcentral:ARCH, built such as
#   docker build -f deploy/Dockerfile --platform linux/ARCH --target core -t hd-core:ARCH .
# On a machine of the other architecture, Docker runs them through QEMU (binfmt), which
# docker/setup-qemu-action registers. Needs docker and file.
# It prints a line per check and exits with 1 at the first one that fails.
set -euo pipefail

arch="${1:?usage: bash scripts/test-image-arch.sh amd64|arm64}"
case "$arch" in
  amd64) elf='x86-64' ;;
  arm64) elf='ARM aarch64' ;;
  *) echo "no such architecture: $arch (amd64 or arm64)" >&2; exit 2 ;;
esac
for tool in docker file; do
  command -v "$tool" >/dev/null || { echo "$tool is needed" >&2; exit 2; }
done

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

# image, binary, what to run it with, what its output holds
check() {
  local image="$1" binary="$2" expected="$4" container kind output
  local -a args
  read -r -a args <<< "$3"

  [ "$(docker image inspect --format '{{.Architecture}}' "$image")" = "$arch" ] \
    || fail "$image is not an image for $arch"
  echo "ok: $image is for $arch"

  container="$(docker create --platform "linux/$arch" "$image")"
  docker cp -q "$container:/usr/local/bin/$binary" "$work/$binary"
  docker rm -f "$container" >/dev/null
  kind="$(file -b "$work/$binary")"
  [[ "$kind" == "ELF 64-bit"*", $elf,"* ]] || fail "$image's $binary is not for $arch: $kind"
  echo "ok: $image's $binary is an ELF executable for $arch"

  # The Assistant exits with an error, which is what it is expected to print.
  output="$(docker run --rm --platform "linux/$arch" "$image" "${args[@]}" 2>&1)" || true
  grep -qF -- "$expected" <<< "$output" \
    || fail "$image's $binary did not run: ${output:0:400}"
  echo "ok: $image's $binary runs"
}

check "hd-core:$arch" hd openapi '"openapi"'
check "hd-assistant:$arch" hd-assistant '' 'HD_ASSISTANT_MODEL_PROVIDER'
check "hd-zabbix:$arch" hd-zabbix --version 'hd-zabbix '
check "hd-meshcentral:$arch" hd-meshcentral --version 'hd-meshcentral '

echo "The four images are for $arch and run there."
