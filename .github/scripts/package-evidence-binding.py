"""Check package catalog build-input hashes against committed source files."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import PurePosixPath
import re
import subprocess
import sys

CATALOGS = ("image-package-evidence.json", "image-omarchy-package-evidence.json")


def git(*args):
    return subprocess.run(
        ["git", "--no-replace-objects", "--literal-pathspecs", *args],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True,
    ).stdout


def commit(revision):
    return git("rev-parse", "--verify", "--end-of-options", revision + "^{commit}").decode().strip()


def catalog_inputs(revision, name):
    catalog = json.loads(git("cat-file", "blob", f"{revision}:.github/scripts/{name}"))
    inputs = Counter()
    for entry in catalog["entries"]:
        for path, digest in entry["ownership"].get("build_inputs", {}).items():
            clean = PurePosixPath(path)
            if (not path.startswith("api/crates/layer4-runtime/") or clean.as_posix() != path
                    or ".." in clean.parts or re.fullmatch(r"[A-Za-z0-9._/-]+", path) is None
                    or re.fullmatch(r"[0-9a-f]{64}", digest) is None):
                raise ValueError("Invalid package evidence build input")
            inputs[path, digest] += 1
    if not inputs:
        raise ValueError("Package evidence catalog has no build-input bindings")
    return inputs


def source_hash(revision, path):
    entry = git("ls-tree", "-z", revision, "--", path)
    if not entry.startswith((b"100644 blob ", b"100755 blob ")):
        return None
    header, _, _ = entry.partition(b"\t")
    blob = header.split()[-1].decode()
    return sha256(git("cat-file", "blob", blob)).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("catalog_ref", help="commit containing the package catalogs")
    parser.add_argument("source_refs", nargs="+", help="commits containing the bound inputs")
    args = parser.parse_args()
    try:
        catalog = commit(args.catalog_ref)
        bindings = {name: catalog_inputs(catalog, name) for name in CATALOGS}
        paths = {path for inputs in bindings.values() for path, _ in inputs}
        passed = True
        for ref in args.source_refs:
            revision = commit(ref)
            hashes = {path: source_hash(revision, path) for path in sorted(paths)}
            for name, inputs in bindings.items():
                mismatches = Counter()
                for (path, digest), count in inputs.items():
                    if hashes[path] != digest:
                        mismatches[path] += count
                total = sum(inputs.values())
                matched = total - sum(mismatches.values())
                print(f"{revision[:12]} {name}: {matched}/{total} build-input bindings match")
                for path, count in sorted(mismatches.items()):
                    print(f"  {path}: {count} mismatched or missing bindings", file=sys.stderr)
                passed &= not mismatches
    except (subprocess.CalledProcessError, ValueError, TypeError, KeyError, AttributeError):
        print("Could not read package evidence build-input bindings", file=sys.stderr)
        return 1
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
