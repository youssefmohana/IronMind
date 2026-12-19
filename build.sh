#!/bin/bash
# Build the bootable image into esp/EFI/BOOT/BOOTX64.EFI
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/rustos-target}"
cargo build -p kernel --target x86_64-unknown-uefi --release
mkdir -p esp/EFI/BOOT
cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/rustos.efi" esp/EFI/BOOT/BOOTX64.EFI
ls -l esp/EFI/BOOT/BOOTX64.EFI
