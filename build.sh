#!/bin/bash
# Build the bootable image into esp/EFI/BOOT/BOOTX64.EFI, and with "./build.sh node"
# the light one without a desktop into node/EFI/BOOT/BOOTX64.EFI. "./build.sh host"
# makes tools/iron-host, which builds projects for IronMind on this computer.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/rustos-target}"
if [ "${1:-}" = host ]; then
  cargo build -p iron-host --release
  cp "$CARGO_TARGET_DIR/release/iron-host" tools/iron-host
  exit
fi
# Programs first: the kernel carries the built-in jobs, and the tests use hello-rust and winapi.
cargo build -p programs --target x86_64-unknown-uefi --release
for p in hello hog spin winapi train infer benchmark chat attack crt; do
  name=$p; [ $p = hello ] && name=hello-rust; [ $p = benchmark ] && name=bench; [ $p = crt ] && name=ucrt
  cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/$p.efi" "pe/apps/$name.exe"
done
to=esp features=()
# In a folder of its own, so that changing between the two does not build all again.
[ "${1:-}" = node ] && to=node features=(--no-default-features) && export CARGO_TARGET_DIR="$CARGO_TARGET_DIR-node"
cargo build -p kernel --target x86_64-unknown-uefi --profile kernel "${features[@]}"
mkdir -p $to/EFI/BOOT
cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/kernel/rustos.efi" $to/EFI/BOOT/BOOTX64.EFI
ls -l $to/EFI/BOOT/BOOTX64.EFI
