#!/usr/bin/env bash
set -euo pipefail
image=$1
name=workspace-continuity-"$GITHUB_RUN_ID"
docker volume create "$name" >/dev/null
cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    docker volume rm "$name" >/dev/null
    ! docker container inspect "$name" >/dev/null 2>&1
    ! docker volume inspect "$name" >/dev/null 2>&1
}
trap cleanup EXIT
export CHRONO_RUNTIME_CONTROL_TOKEN CHRONO_RUNTIME_HOME_IDENTITY
CHRONO_RUNTIME_CONTROL_TOKEN=$(openssl rand -hex 32)
CHRONO_RUNTIME_HOME_IDENTITY=$(node -p 'require("node:crypto").randomBytes(32).toString("base64url")')
docker run -d --name "$name" --network none --read-only --cap-drop ALL \
    --security-opt no-new-privileges=true --pids-limit 128 --memory 1g --cpus 2 \
    --tmpfs /tmp:rw,nosuid,nodev,size=536870912,mode=1777 \
    --tmpfs /var/lib/cma-runtime:rw,nosuid,nodev,size=67108864,uid=10001,gid=10001,mode=700 \
    --tmpfs /var/lib/cma-transfer:rw,nosuid,nodev,size=536870912,uid=10001,gid=10001,mode=700 \
    --mount "type=volume,source=$name,target=/home/cma" \
    --mount "type=bind,source=$GITHUB_WORKSPACE/.github/scripts,target=/opt/workspace-proof,readonly" \
    --env CHRONO_RUNTIME_CONTROL_TOKEN --env CHRONO_RUNTIME_HOME_IDENTITY \
    --env CHRONO_SANDBOX_ID=release-image-probe --env TMPDIR=/var/lib/cma-transfer \
    --env CHRONO_SANDBOX_REACHES=chrono-llm-public,ornn-api --env CHRONO_PLATFORM_BASE_URL=http://127.0.0.1:9192 \
    "$image" >/dev/null
docker exec "$name" node /opt/workspace-proof/diag-workspace-continuity.mjs
