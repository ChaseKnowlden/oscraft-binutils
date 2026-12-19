#!/bin/sh
set -eu

if [ "$(uname -s)" != Linux ]; then
    printf '%s\n' 'oscraft-binutils installation requires Linux.' >&2
    exit 1
fi

# Run Cargo from the workspace so rustup selects the pinned toolchain.
cd "$(dirname "$0")/.."
exec cargo install --locked --path crates/cli --root /mnt/lfs/tools
