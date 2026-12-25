#!/usr/bin/env bash
set -euo pipefail

target="x86_64-unknown-linux-musl"
musl_cc="${MUSL_CC:-x86_64-linux-musl-gcc}"

rustup target add "$target"

export CC_x86_64_unknown_linux_musl="$musl_cc"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="$musl_cc"

cargo build --release --target "$target"

echo "built target/$target/release/mediastack-rs"
