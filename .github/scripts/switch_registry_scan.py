"""Validate the checked-in switch registry against product and CI source."""

import argparse
import subprocess
import sys
from pathlib import Path

from switch_registry.history import compare_history
from switch_registry.schema import InvalidRegistry
from switch_registry.validate import run


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root", type=Path, default=Path(__file__).resolve().parents[2]
    )
    parser.add_argument(
        "--base", default="", help="check identity retention against a Git revision"
    )
    args = parser.parse_args(argv)
    try:
        registry, diagnostics = run(args.root.resolve())
        if args.base:
            diagnostics.extend(compare_history(args.root, args.base, registry))
    except InvalidRegistry as error:
        print(f"switch registry: {error}", file=sys.stderr)
        return 1
    except (
        KeyError,
        TypeError,
        OSError,
        ValueError,
        RecursionError,
        subprocess.SubprocessError,
    ):
        print("switch registry: unable to analyze checked input", file=sys.stderr)
        return 1
    for diagnostic in diagnostics:
        print(diagnostic, file=sys.stderr)
    if diagnostics:
        return 1
    print(
        f"Switch registry v{registry.version} verified {len(registry.entries)} entries"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
