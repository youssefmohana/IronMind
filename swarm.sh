#!/bin/bash
# Start a team of light IronMind machines in QEMU, for example: ./swarm.sh 4
# With "./swarm.sh 4 desktop" the first one has the full desktop, in a window.
# They find each other by themselves. This terminal is the first one's shell: try
# "team", "tell all uname -a" or "tell any run train --wait". The others end with it.
# Settings: MEMORY (128M) and CORES (1) of each machine, KEY (a new one each time),
# TEAM_NET (address:port, to run several teams side by side), FIRST (1), the number of
# the first machine, to add to a team that runs already, with its KEY.
# The machines share a virtual network that stays inside this computer.
set -euo pipefail
cd "$(dirname "$0")"
count=${1:-3}
if [ -z "${NO_BUILD:-}" ]; then
  ./build.sh node
  if [ "${2:-}" = desktop ]; then ./build.sh; fi
fi
fw=/usr/share/OVMF
work=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT
cp -r node/EFI "$work/"
mkdir "$work/boot" && mv "$work/EFI" "$work/boot/"
echo "${KEY:-$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')}" > "$work/boot/team.txt"
network="socket,mcast=${TEAM_NET:-230.0.0.1:7770},localaddr=127.0.0.1"
accel=tcg cpu=max
if [ -w /dev/kvm ]; then accel=kvm cpu=host; fi

machine() { # number, then more arguments for QEMU; run it in a subshell
  local n=$1; shift
  cp "$fw/OVMF_VARS_4M.fd" "$work/vars$n"
  exec qemu-system-x86_64 -machine q35 -accel $accel -cpu $cpu -smp "${CORES:-1}" -m "${MEMORY:-128M}" \
    -netdev "$network,id=net" \
    -device "virtio-net-pci,netdev=net,disable-legacy=off,mac=52:54:00:49:4d:$(printf %02x "$n"),romfile=" \
    -drive if=pflash,format=raw,readonly=on,file="$fw/OVMF_CODE_4M.fd" \
    -drive if=pflash,format=raw,file="$work/vars$n" \
    -drive if=none,id=boot,format=raw,readonly=on,file=fat:"$work/boot" -device virtio-blk-pci,drive=boot,romfile= \
    -vga none -display none -monitor none -rtc base=localtime "$@"
}
first=${FIRST:-1}
for n in $(seq $((first + 1)) $((first + count - 1))); do
  machine "$n" -serial "file:${LOGS:-$work}/node$n.log" < /dev/null &
done
if [ "${2:-}" != desktop ]; then
  (machine "$first" -serial stdio)
  exit
fi
mkdir -p "$work/desktop"
cp -r esp/EFI "$work/boot/team.txt" "$work/desktop/"
export DISK="${DISK:-disk.img}" ESP="$work/desktop" MAC=52:54:00:49:4d:$(printf %02x "$first")
export NETWORK="$network"
[ -e "$DISK" ] || ./disk.sh "$DISK" create 1024
bash ./qemu.sh -serial stdio -monitor "${MONITOR:-none}" "${@:3}"
