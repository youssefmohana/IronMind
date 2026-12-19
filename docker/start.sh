#!/bin/bash
# Runs inside the container: boots IronMind and serves its screen on port 8080.
# Models (.gguf files) in /models, and any .gguf.sha256 pins, are copied to a new IronMind disk.
set -euo pipefail
cd "$(dirname "$0")"
data="${DATA:-/data}" models="${MODELS:-/models}" port="${PORT:-8080}"
disk() { "${DISK_TOOL:-rustos-disk}" "$@"; }

export DISK="$data/disk.img"
if [ ! -e "$DISK" ]; then
  disk "$DISK.new" create "${DISK_MB:-4096}"
  for m in "$models"/*.gguf "$models"/*.gguf.sha256; do
    [ -e "$m" ] && disk "$DISK.new" put "$m" "/models/$(basename "$m")"
  done
  mv "$DISK.new" "$DISK"
fi

websockify --web "${NOVNC:-/usr/share/novnc}" "$port" 127.0.0.1:5900 >/dev/null 2>&1 &
trap 'kill %1 2>/dev/null || true' EXIT
echo
echo "Open http://localhost:$port/vnc.html?autoconnect=1&resize=scale"
[ -w /dev/kvm ] || echo "No /dev/kvm: IronMind is emulated, which is much slower."
echo
ESP="${ESP:-esp}" bash "${QEMU_SH:-./qemu.sh}" -vnc 127.0.0.1:0 -serial mon:stdio
