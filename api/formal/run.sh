#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd -P)
exec "$root/.agents/skills/cma-crate-change/cma-crate-change" compat "$@"
