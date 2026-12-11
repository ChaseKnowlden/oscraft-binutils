#!/bin/sh
set -eu

if [ "$(uname -s)" != Linux ]; then
    printf '%s\n' 'oscraft-binutils installation requires Linux.' >&2
    exit 1
fi

cd "$(dirname "$0")"
prefix=/mnt/lfs/tools

if [ ! -x bin/oscraft-binutils ]; then
    printf '%s\n' 'Run install.sh from the extracted Linux binary release archive.' >&2
    exit 1
fi

install -d "$prefix/bin"
exec install -m 755 bin/* "$prefix/bin/"
