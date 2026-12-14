#!/usr/bin/env bash
set -euo pipefail

profile=${WEB_PREVIEW_PROFILE:?}
case "$profile" in
  default|html|outbound|opening) ;;
  *) echo "Unknown preview profile" >&2; exit 1 ;;
esac
scratch=$(mktemp -d "${RUNNER_TEMP:?}/web-preview.XXXXXXXX")
trap 'find "$scratch" -depth -delete' EXIT
for attempt in 1 2; do
  destination="$scratch/$attempt"
  if timeout --kill-after=5s 70s gh run download "${GITHUB_RUN_ID:?}" \
    --repo "${GITHUB_REPOSITORY:?}" --name "web-preview-$profile" --dir "$destination"; then
    node -e 'const info = require(process.argv[1]); if (info.revision !== process.env.GITHUB_SHA) throw new Error("Web preview revision mismatch");' \
      "$destination/build-info.json"
    test ! -e dist
    mv -- "$destination" dist
    exit 0
  fi
  printf 'Web preview %s download attempt %s/2 failed\n' "$profile" "$attempt" >&2
done
echo "::error title=Web preview unavailable::Both bounded download attempts failed for $profile."
exit 1
