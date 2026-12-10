#!/usr/bin/env bash
set -eu

# Both cma targets need the runner's full compiler memory budget.
mode=-s
previous=''
for arg in "$@"; do
  if [[ "$previous" == --crate-name && "$arg" == cma ]]; then
    mode=-x
    break
  fi
  previous="$arg"
done
exec 9>"$RUNNER_TEMP/archive-rustc.lock"
flock "$mode" 9
exec "$@"
