#!/bin/bash
# Build IronMind and boot it in QEMU. Extra arguments go to QEMU.
# The default window also has a keyboard; add "-display none" to use only this terminal.
# Settings: DISK, MEMORY (2G), CORES (up to 8), AUDIO, MONITOR.
set -euo pipefail
cd "$(dirname "$0")"
./build.sh
# The IronMind disk. Created once, then kept.
export DISK="${DISK:-disk.img}" ESP=esp
[ -e "$DISK" ] || ./disk.sh "$DISK" create 1024
# Sound goes to PulseAudio when it is there. Windows has it in WSL.
[ -n "${PULSE_SERVER:-}" ] && export AUDIO="${AUDIO:-pa}"
exec bash ./qemu.sh -serial stdio -monitor "${MONITOR:-none}" "$@"
