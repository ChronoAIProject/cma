#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd -P)
exec "$root/.agents/skills/verify/verify" compat "$@"
