# IronMind in the browser: builds the kernel, then runs it in QEMU and shows its
# screen on port 8080. Use ../demo.sh, or:
#   docker build -t rustos -f docker/Dockerfile .
#   docker run --rm -p 127.0.0.1:8080:8080 --device /dev/kvm -v rustos-disk:/data rustos
FROM rust:1-slim-trixie AS build
RUN rustup target add x86_64-unknown-uefi
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY ai ai
COPY bench bench
COPY wasm wasm
COPY pe pe
COPY team team
COPY seal seal
COPY pack pack
COPY panel panel
COPY host host
COPY rt rt
COPY programs programs
COPY fs fs
COPY llm llm
COPY sh sh
COPY ui ui
COPY kernel kernel
ENV CARGO_TARGET_DIR=/target
RUN cargo build --locked --profile kernel -p kernel --target x86_64-unknown-uefi \
 && cargo build --locked --release -p fs --example disk

FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends qemu-system-x86 ovmf novnc websockify \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /target/x86_64-unknown-uefi/kernel/rustos.efi /rustos/esp/EFI/BOOT/BOOTX64.EFI
COPY --from=build /target/release/examples/disk /usr/local/bin/rustos-disk
COPY qemu.sh docker/start.sh /rustos/
VOLUME /data
EXPOSE 8080
CMD ["bash", "/rustos/start.sh"]
