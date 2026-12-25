#!/usr/bin/env bash
# Servisi kurar. Root ile çalıştırın: sudo ./scripts/install-service.sh
# Önce `cargo build --release` yapılmış olmalı.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(id -u)" = 0 ] || { echo "root gerekli: sudo $0" >&2; exit 1; }
for b in xeliburcenterd xeliburcenter; do
  [ -x "target/release/$b" ] || { echo "target/release/$b yok; önce: cargo build --release" >&2; exit 1; }
done
install -Dm755 target/release/xeliburcenterd /usr/local/bin/xeliburcenterd
install -Dm755 target/release/xeliburcenter  /usr/local/bin/xeliburcenter
install -Dm644 packaging/xeliburcenterd.service /etc/systemd/system/xeliburcenterd.service
# Açılışta modüller yüklensin
echo "options ec_sys write_support=1" > /etc/modprobe.d/xeliburcenter.conf
printf 'ec_sys\nacpi_call\n' > /etc/modules-load.d/xeliburcenter.conf
getent group xeliburcenter >/dev/null || groupadd --system xeliburcenter
SUDO_USER_NAME="${SUDO_USER:-}"
if [ -n "$SUDO_USER_NAME" ]; then usermod -aG xeliburcenter "$SUDO_USER_NAME"; echo "$SUDO_USER_NAME 'xeliburcenter' grubuna eklendi (oturumu yeniden açın)."; fi
systemctl daemon-reload
systemctl enable xeliburcenterd.service
# Güncellemede yeni ikili/ayarlar devreye girsin diye yeniden başlat (çalışmıyorsa başlatır).
systemctl restart xeliburcenterd.service
echo "Kuruldu. Durum: systemctl status xeliburcenterd"
