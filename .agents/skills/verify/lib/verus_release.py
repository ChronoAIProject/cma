"""Locate the Verus executable installed by the skill."""

import os
from pathlib import Path


def executable():
    if "VERUS" in os.environ:
        return Path(os.environ["VERUS"]).resolve()
    from context import Checkout
    return Checkout(Path(__file__).resolve().parents[1]).tools / "verus/verus"
