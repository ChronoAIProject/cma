#!/bin/sh
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
export RUST_MIN_STACK=33554432
exec python3 -Bu "$here/check.py" "$@"
