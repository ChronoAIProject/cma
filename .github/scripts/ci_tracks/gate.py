"""Required checks distinguish intentional path skips from missing evidence."""

import json
import os
from pathlib import Path
import re
import sys

from ci_events import full_ci_required
from version_label import deployables

EXPECTED = {
    "repo": {"repo", "version-label"},
    "am": {"rust-test-build", "am", "am-images", "runtime-images", "omarchy"},
    "eg": {"rust-test-build", "eg", "eg-images", "runtime-images", "omarchy"},
    "web": {"web", "web-images"},
}
RUNTIME = {"runtime-images", "omarchy"}
PRODUCT_IMAGES = RUNTIME | {"am-images", "eg-images", "web-images"}


def evaluate(track, needs, *, full=False, split=False, image_skip_enabled=False):
    expected = EXPECTED[track]
    if split and track == "eg":
        expected = expected - RUNTIME
    if set(needs) != expected | {"changes"}:
        raise ValueError("missing or unexpected gate dependency")
    changes = needs["changes"]
    outputs = changes.get("outputs", {})
    if changes.get("result") != "success" or outputs.get("repo") != "true":
        raise ValueError("selection did not succeed")
    booleans = {key: outputs.get(key) for key in ("repo", "am", "eg", "web")}
    if any(value not in {"true", "false"} for value in booleans.values()):
        raise ValueError("invalid track selection schema")
    tracks = json.loads(outputs.get("test_tracks", "null"))
    if not isinstance(tracks, dict) or any(type(value) is not bool for value in tracks.values()):
        raise ValueError("invalid test track schema")
    if tracks != {key: value == "true" for key, value in booleans.items()}:
        raise ValueError("inconsistent test track outputs")
    if full and not all(tracks.values()):
        raise ValueError("full CI event requires every product track")
    images = deployables(json.loads(outputs.get("deployables", "null")))
    image_candidate = outputs.get("pr_image_candidate")
    if split and image_candidate not in ("none", "mongo-validation-only"):
        raise ValueError("invalid PR image candidate")
    if split and image_candidate == "mongo-validation-only" and (
        full or images
        or not any(tracks[product] for product in ("am", "eg", "web"))
    ):
        raise ValueError("PR image candidate conflicts with required coverage")
    skip_images = split and image_skip_enabled and image_candidate == "mongo-validation-only"
    for rust_track in ("am", "eg"):
        packages = json.loads(outputs.get(rust_track + "_packages", "null"))
        if not isinstance(packages, list) or any(not isinstance(name, str) for name in packages) or packages != sorted(set(packages)):
            raise ValueError("invalid package selection schema")
        if any(not isinstance(name, str) or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_-]*", name) for name in packages):
            raise ValueError("invalid package name")
        if bool(packages) != (outputs[rust_track] == "true"):
            raise ValueError("package selection disagrees with selected track")
    selected = outputs.get(track)
    if selected not in {"true", "false"} or (track == "repo" and selected != "true"):
        raise ValueError("invalid track selection")
    required = expected.copy() if tracks[track] else set()
    if track in ("am", "eg") and (tracks["am"] or tracks["eg"]):
        required.update(expected & (RUNTIME | {"rust-test-build"}))
    if skip_images:
        required -= PRODUCT_IMAGES
    for job in expected:
        result = needs[job].get("result")
        if result != ("success" if job in required else "skipped"):
            raise ValueError(f"unexpected result for {job}: {result}")
    return "passed" if required else "skipped-by-path"


def main():
    try:
        event = json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text())
        event_name, repository = os.environ['GITHUB_EVENT_NAME'], os.environ['GITHUB_REPOSITORY']
        full = full_ci_required(event, event_name, repository)
        if sys.argv[2:] not in ([], ["--split"]):
            raise ValueError("invalid gate options")
        image_skip_enabled = (
            os.environ.get("PR_IMAGE_SKIP_ENABLED") == "true" and not full
            and event_name == "pull_request"
            and event['pull_request']['head']['repo']['full_name'] == repository
        )
        result = evaluate(sys.argv[1], json.loads(os.environ["NEEDS"]), full=full,
                          split=sys.argv[2:] == ["--split"],
                          image_skip_enabled=image_skip_enabled)
    except (IndexError, KeyError, OSError, TypeError, ValueError) as error:
        print(f"::error::Track gate failed: {error}")
        return 1
    print(result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
