"""Retain completed incremental sessions from the build that actually started."""
import json
import os
import re
from pathlib import Path

from staging_cd_build_cache import bridge
from staging_cd_cache_context import context
from staging_cd_cargo_artifact import MAX_BUNDLE_BYTES, MAX_EXPANDED_BYTES, index_name, require


def checkpoint(root, component):
    record = root / "building.json"
    if not record.is_file():
        return None
    state = json.loads(record.read_text())
    name = "interrupted-" + index_name(component, state["family"], state["prefix"])
    require(re.fullmatch(r"[0-9a-f]{32}", state["namespace"]), "namespace")
    dest = root / "interrupted"
    require(not dest.exists(), "destination")
    tool = bridge()
    tool.transfer("extract-interrupted", dest, namespace=state["namespace"], compact_registry=True,
                  timeout=105, max_archive=MAX_BUNDLE_BYTES, max_content=MAX_EXPANDED_BYTES)
    # Only a nonempty bounded selection of completed groups sets this marker.
    require(int((dest / "compacted").read_text()) > 0, "empty")
    (dest / "compacted").unlink()
    tool.seal(dest, state["prefix"], family=state["family"], interrupted=True,
              max_archive=MAX_BUNDLE_BYTES, max_content=MAX_EXPANDED_BYTES)
    return name


if __name__ == "__main__":
    name = checkpoint(context(os.environ), os.environ["CD_COMPONENT"])
    if name:
        with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
            print("artifact=" + name, file=output)
