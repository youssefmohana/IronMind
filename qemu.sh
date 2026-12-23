#!/bin/bash
# Boot IronMind in QEMU. ESP is the folder with the kernel, DISK the disk image.
# AUDIO is where the sound goes, such as pa, alsa or wav,path=file.wav.
# SCREEN is the screen size the firmware starts in, such as 1280x800 or 3840x2160.
# NETWORK is a QEMU network, by default one that reaches the internet; see swarm.sh.
# Extra arguments go to QEMU.
# The guest's memory is allocated before it boots, as on a real machine, so loading
# a model never waits for the host to find memory.
set -euo pipefail
fw=/usr/share/OVMF
vars=$(mktemp)
trap 'rm -f "$vars"' EXIT
cp "$fw/OVMF_VARS_4M.fd" "$vars"
accel=tcg,thread=multi cpu=max
if [ -w /dev/kvm ]; then accel=kvm cpu=host; fi
cores=$(nproc)
screen=${SCREEN:-1920x1080}
width=${screen%x*} height=${screen#*x}
qemu-system-x86_64 -machine q35 -accel $accel -cpu $cpu -smp "${CORES:-$((cores > 8 ? 8 : cores))}" \
  -m "${MEMORY:-2G}" -mem-prealloc \
  -netdev "${NETWORK:-user},id=net" -device virtio-net-pci,netdev=net,disable-legacy=off,mac="${MAC:-52:54:00:12:34:56}" \
  -drive if=pflash,format=raw,readonly=on,file="$fw/OVMF_CODE_4M.fd" \
  -drive if=pflash,format=raw,file="$vars" \
  -drive format=raw,file=fat:rw:"$ESP" \
  -drive if=none,id=disk,format=raw,file="$DISK" -device nvme,drive=disk,serial=rustos \
  -audiodev "${AUDIO:-none},id=sound" -device AC97,audiodev=sound \
  -device qemu-xhci,id=usb -device usb-kbd,bus=usb.0 \
  -vga none -device VGA,xres="$width",yres="$height",vgamem_mb=$((width * height * 4 / 1048576 + 1)) -rtc base=localtime "$@"
