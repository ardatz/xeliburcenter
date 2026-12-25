#!/usr/bin/env bash
# Servisi kaldırır ve fanları EC otomatiğine bırakır. sudo ./scripts/uninstall-service.sh
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "root gerekli" >&2; exit 1; }
systemctl disable --now xeliburcenterd.service 2>/dev/null || true
/usr/local/bin/xeliburcenter fan auto 2>/dev/null || true
rm -f /etc/systemd/system/xeliburcenterd.service /etc/modprobe.d/xeliburcenter.conf /etc/modules-load.d/xeliburcenter.conf \
      /usr/local/bin/xeliburcenterd /usr/local/bin/xeliburcenter
systemctl daemon-reload
echo "Kaldırıldı. Ayarlar /var/lib/xeliburcenter içinde duruyor."
