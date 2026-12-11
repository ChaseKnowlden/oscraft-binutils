#!/bin/sh
set -eu

if [ "$(uname -s)" != Linux ]; then
    printf '%s\n' 'oscraft-binutils installation requires Linux.' >&2
    exit 1
fi

cd "$(dirname "$0")"
prefix=/mnt/lfs/tools

if [ -d bin ]; then
    install -d "$prefix/bin"
    exec install -m 755 bin/* "$prefix/bin/"
fi

# Run Cargo from the workspace so rustup selects the pinned toolchain.
exec cargo install --locked --path crates/cli --root "$prefix"
