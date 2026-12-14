#!/bin/sh
set -eu

# Mount procfs for this test's PID namespace and execute it as the CI user.
exec sudo -n -E /usr/bin/unshare --pid --fork --kill-child --mount-proc \
    --setgid "$(id -g)" --setuid "$(id -u)" -- "$@"
