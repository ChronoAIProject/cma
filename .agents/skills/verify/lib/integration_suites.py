"""Classify integration test roots and protect their Cargo target inventory."""

from dataclasses import dataclass
import os
from pathlib import Path
import tomllib

import charter
from catalog import read_registry
from refusals import require

DIRECTORY = "api/tests/integration"
LAUNCHER_ENV = (
    "CMA_INTEGRATION_MONGO_BACKEND",
    "CMA_INTEGRATION_MONGO_IMAGE",
    "CMA_INTEGRATION_MONGO_TIMEOUT",
    "CMA_INTEGRATION_DOCKER",
    "CMA_INTEGRATION_DOCKER_HOST",
    "CMA_INTEGRATION_MONGOD",
    "CMA_INTEGRATION_MONGOSH",
    "CMA_INTEGRATION_BROWSER",
    "CMA_INTEGRATION_WEB_DIR",
    "CMA_INTEGRATION_BUILD_BINS",
    "CMA_INTEGRATION_TEST_BINS",
)


@dataclass(frozen=True)
class Suite:
    targets: tuple[str, ...]
    has_features: bool


def targets(root, packages, graph, *, previous=False):
    suites = {}
    for directory, name in sorted(graph.directories.items()):
        package = packages[name]
        facts = charter.facts(package) if "metadata" in package else None
        facts = facts if isinstance(facts, dict) else {}
        in_directory = (root / directory).is_relative_to(root / DIRECTORY)
        claimed = ("integration" in (facts.get("side"), facts.get("layer")) or facts.get("role") == "test")
        if not claimed and (previous or not in_directory):
            continue
        require(in_directory and charter.integration_suite(package, workspace_root=root / "api"),
                "BOUNDARY-TARGET",
                f"{name}: integration package must be an unpublished test-only Cargo root with enabled tests")
        require(not graph.reverse[name], "BOUNDARY-DIRECTION",
                f"{name}: integration package has consumers {sorted(graph.reverse[name])}")

        # Cargo metadata does not report harness = false, and a custom harness
        # can print a list or return success without running libtest cases.
        manifest = Path(package["manifest_path"])
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        require(all(row.get("harness", True) is True for row in data.get("test", [])),
                "BOUNDARY-TARGET", f"{name}: integration targets must use the standard test harness")
        product_paths = ("src/lib.rs", "src/main.rs", "src/bin", "build.rs", "formal/coverage.tsv",
                         "formal/obligations.tsv", "formal/client", "formal/negative", "formal/open")
        require(not any((manifest.parent / path).exists() or (manifest.parent / path).is_symlink()
                        for path in product_paths), "BOUNDARY-TARGET",
                f"{name}: integration package contains product sources or proof inputs")
        names = tuple(sorted(target["name"] for target in package["targets"]))
        suites[name] = Suite(names, bool(package["features"]))
    return suites


def compare(current, graph, previous, old_graph):
    before_names = set(old_graph.directories.values()) - previous.keys()
    for directory, name in graph.directories.items():
        if name in current:
            require(name not in before_names and
                    old_graph.directories.get(directory) not in before_names,
                    "INV-COMPILER", f"{name}: a previous product package cannot become an integration-only suite")
    for name, old in previous.items():
        new = current.get(name)
        missing = set(old.targets) - set(new.targets if new else ())
        require(not missing, "BOUNDARY-MISSING", f"{name}: removed integration test targets {sorted(missing)}")


def require_unaccepted(registry, suites):
    if suites:
        accepted = read_registry(registry).keys() & suites.keys()
        require(not accepted, "ACCEPT-ENTRY", f"Integration-only packages have acceptance entries {sorted(accepted)}")


def launcher(checkout):
    """Use a trusted fixture supervisor supplied outside the source under test."""
    path = Path(checkout.environment().get("CMA_INTEGRATION_TEST_RUNNER", ""))
    if path.is_absolute():
        path = path.resolve()
    require(path.is_absolute() and path.is_file() and os.access(path, os.X_OK)
            and not path.is_relative_to(checkout.root.resolve()), "SUITE-ENVIRONMENT",
            "Set CMA_INTEGRATION_TEST_RUNNER to the approved fixture launcher outside the checkout")
    return path
