#!/bin/bash
# Run IronMind in Docker and use it in the browser. Optional argument: a folder
# with .gguf models, copied to the IronMind disk when it is first made.
#   ./demo.sh [folder]
# The disk is kept in the Docker volume "rustos-disk".
set -euo pipefail
cd "$(dirname "$0")"
docker=(docker)
docker info >/dev/null 2>&1 || docker=(sudo docker) # asks for your password
"${docker[@]}" build -t rustos -f docker/Dockerfile .
options=(--rm -i -p 127.0.0.1:8080:8080 -v rustos-disk:/data)
# The container has no time zone. Such settings count hours west, so turn the sign.
zone=$(date +%:z | tr '+-' '-+')
options+=(-e "TZ=LOC$zone")
[ -t 0 ] && options+=(-t)
[ -e /dev/kvm ] && options+=(--device /dev/kvm)
[ $# -gt 0 ] && options+=(-v "$(realpath "$1"):/models:ro")
exec "${docker[@]}" run "${options[@]}" rustos
