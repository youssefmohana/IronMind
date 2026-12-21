#!/bin/bash
# Build the bootable image into esp/EFI/BOOT/BOOTX64.EFI
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/rustos-target}"
# Programs first: the kernel carries the built-in jobs, and the tests use hello-rust and winapi.
cargo build -p programs --target x86_64-unknown-uefi --release
for p in hello hog spin winapi train infer benchmark chat crt; do
  name=$p; [ $p = hello ] && name=hello-rust; [ $p = benchmark ] && name=bench; [ $p = crt ] && name=ucrt
  cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/$p.efi" "pe/apps/$name.exe"
done
cargo build -p kernel --target x86_64-unknown-uefi --release
mkdir -p esp/EFI/BOOT
cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/rustos.efi" esp/EFI/BOOT/BOOTX64.EFI
ls -l esp/EFI/BOOT/BOOTX64.EFI
