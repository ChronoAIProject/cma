"""Load independent Mongo suite registrations for the runner and its tests."""

import argparse
import json
from pathlib import Path
import re


SUITES = Path(__file__).with_name("mongo-contract-suites")
PREFIX = re.compile(r"(?:[A-Za-z_][A-Za-z0-9_]*::)+")
TARGET = re.compile(r"[A-Za-z_][A-Za-z0-9_-]*")
TEST_NAME = re.compile(r"(?:[A-Za-z_][A-Za-z0-9_]*::)*[A-Za-z_][A-Za-z0-9_]*")


def load_suites(directory=SUITES):
    prefixes = {}
    tests = {}
    for path in sorted(Path(directory).iterdir()):
        if path.is_symlink() or not path.is_file() or path.suffix != ".json":
            raise ValueError(f"Expected a regular suite JSON file: {path.name}")
        with path.open() as source:
            try:
                entry = json.load(source)
            except json.JSONDecodeError as error:
                raise ValueError(f"Invalid JSON in {path.name}: {error}") from error
        if isinstance(entry, dict) and set(entry) == {"prefix"}:
            prefix = entry["prefix"]
            if not isinstance(prefix, str) or PREFIX.fullmatch(prefix) is None:
                raise ValueError(f"Invalid Mongo suite prefix: {path.name}")
            if prefix in prefixes:
                raise ValueError(f"Duplicate Mongo suite prefix in {prefixes[prefix]} and {path.name}")
            prefixes[prefix] = path.name
        elif isinstance(entry, dict) and set(entry) == {"package", "binary", "test"}:
            package, binary, test = entry["package"], entry["binary"], entry["test"]
            if not all(isinstance(value, str) and pattern.fullmatch(value) for value, pattern in (
                (package, TARGET), (binary, TARGET), (test, TEST_NAME),
            )):
                raise ValueError(f"Invalid exact Mongo test registration: {path.name}")
            key = (package, binary, test)
            if key in tests:
                raise ValueError(f"Duplicate exact Mongo test in {tests[key]} and {path.name}")
            tests[key] = path.name
        else:
            raise ValueError(f"Suite registration needs a prefix or an exact package, binary and test: {path.name}")
    if not prefixes and not tests:
        raise ValueError("Mongo suite registry must not be empty")
    return sorted(prefixes), sorted(tests)


def load_prefixes(directory=SUITES):
    prefixes, _ = load_suites(directory)
    return prefixes


def suite_filter(directory=SUITES):
    prefixes, tests = load_suites(directory)
    return " | ".join([
        *(f"test({prefix})" for prefix in prefixes),
        *(f"(package(={package}) & binary(={binary}) & test(={test}))" for package, binary, test in tests),
    ])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    output = parser.add_mutually_exclusive_group(required=True)
    output.add_argument("--filter", action="store_true")
    output.add_argument("--prefixes", action="store_true")
    args = parser.parse_args()
    try:
        print(suite_filter() if args.filter else json.dumps(load_prefixes()))
    except (OSError, ValueError) as error:
        parser.exit(1, f"Mongo suite registry failed: {error}\n")


if __name__ == "__main__":
    main()
