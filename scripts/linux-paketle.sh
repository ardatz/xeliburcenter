#!/bin/sh
# deb ve rpm paketlerini kapsayıcıda derler (Docker gerekir). Çıktı: dist/
# Kullanım: scripts/linux-paketle.sh deb|rpm
# Derlemeyi kısmak için: DOCKER_ARGS="--cpuset-cpus=8-11" NICE=19
# deb, eski sürümlerde de açılsın diye Ubuntu 22.04'te derlenir.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
tur="${1:?deb ya da rpm}"
case "$tur" in
  deb) imaj=ubuntu:22.04
       hazirla='export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq build-essential curl ca-certificates pkg-config file libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev >/dev/null' ;;
  rpm) imaj=fedora:latest
       hazirla='dnf install -y -q gcc gcc-c++ make curl pkgconf-pkg-config file rpm-build webkit2gtk4.1-devel gtk3-devel libayatana-appindicator-gtk3-devel librsvg2-devel openssl-devel' ;;
  *) echo "deb ya da rpm" >&2; exit 1 ;;
esac
mkdir -p "$root/dist"
# shellcheck disable=SC2086
docker run --rm ${DOCKER_ARGS:-} \
  -v "$root":/kaynak:ro -v "$root/dist":/cikti \
  -v xeliburcenter-cargo-"$tur":/root/.cargo -v xeliburcenter-rustup-"$tur":/root/.rustup -v xeliburcenter-target-"$tur":/is/target \
  -e HEDEF_UID="$(id -u)" -e HEDEF_GID="$(id -g)" \
  "$imaj" nice -n "${NICE:-0}" bash -c "set -euo pipefail
    $hazirla
    [ -x /root/.cargo/bin/cargo ] || curl --proto '=https' -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
    . /root/.cargo/env
    command -v cargo-tauri >/dev/null || cargo install tauri-cli --version '^2' --locked
    cd /kaynak && tar --exclude=./target --exclude=./dist --exclude=./ui/node_modules -cf - . | (cd /is && tar -xf -)
    cd /is && cargo build --release --locked -p xservice -p xcli
    cd ui && cargo tauri build --bundles $tur
    cp /is/target/release/bundle/$tur/*.$tur /cikti/
    chown \$HEDEF_UID:\$HEDEF_GID /cikti/*.$tur"
ls -l "$root/dist"
