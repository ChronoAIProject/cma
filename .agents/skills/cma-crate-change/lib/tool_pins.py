"""Tool versions and release provenance shared by setup and the pipeline."""

import hashlib
import json
from pathlib import Path
import platform

PINS = Path(__file__).resolve().parents[1] / "data/tool-pins.json"
DATA = json.loads(PINS.read_text(encoding="utf-8"))
VERSION = DATA["versions"]
RUST = {name: DATA["rust"][name]["version"] for name in ("workspace", "proof", "nightly")}
RUSTDOC_JSON = DATA["rust"]["rustdoc_json"]
HOST = {("Darwin", "arm64"): "arm64-macos", ("Linux", "x86_64"): "x86-linux"}.get(
    (platform.system(), platform.machine())
)


def pin_id():
    return hashlib.sha256(PINS.read_bytes()).hexdigest()
