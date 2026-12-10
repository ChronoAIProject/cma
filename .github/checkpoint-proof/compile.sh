#!/usr/bin/env bash
set -eu
docker buildx build --build-arg "BUILDKIT_CACHE_MOUNT_NS=$1" --build-arg "CRATE=$2" --build-arg "ROUND=$3" --progress=plain --output type=cacheonly "$RUNNER_TEMP/fixture"
