#!/bin/sh
# Build edex-link-gm: vendor the pinned libgm, apply our patches (PATCHES.md), compile.
set -eu
cd "$(dirname "$0")"
go mod vendor
for p in patches/*.patch; do patch -p1 --forward --silent < "$p"; done
go build -mod=vendor -trimpath -o "${1:-edex-link-gm}" .
