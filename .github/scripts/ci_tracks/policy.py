"""Product ownership policy over Cargo's workspace dependency graph."""

from pathlib import Path, PurePosixPath
import re

# The standalone public-journey runner uses Agent Manager wire fixtures in tests,
# so the AM test track owns it.
AM = frozenset({"cma", "cma-allocator-qualification"})
# The retiree can appear in the comparison base, but never enters a current test suite.
AM_OPTIONAL = frozenset({"cma-journey-probe", "cma-image-manager", "cma-codex-acp"})
EG = frozenset({"cmaeg"})
SHARED = frozenset({"layer1-public", "layer2-core", "layer3-adapter",
                    "cma-runtime", "cma-service-auth", "cmaeg-core"})
RUNTIME_PACKAGES = frozenset({"layer4-runtime", "cma-runtime"})
RUNTIME_RECIPE = "api/crates/layer4-runtime/Dockerfile"
RUNTIME_RECIPE_DIRECTORIES = (
    "api/crates/layer4-runtime/image/",
    "api/crates/layer4-runtime/src/browser/",
    "api/crates/layer4-runtime/src/desktop/",
    "api/crates/layer4-runtime/src/omarchy/",
)
RUNTIME_RECIPE_FILES = frozenset({
    RUNTIME_RECIPE,
    "api/crates/layer4-runtime/src/desktop-browser.py",
    "api/crates/layer4-runtime/src/desktop-browser-test.py",
    "api/crates/layer4-runtime/src/desktop-session.sh",
})
TRACKS = frozenset({"am", "eg", "web"})
BUILD_OWNERS = {
    "api/crates/cma/Dockerfile": {"am"},
    RUNTIME_RECIPE: {"am"},
    "api/crates/cmaeg/Dockerfile": {"eg"},
}
RESPONSES_REPLAY_INPUTS = frozenset({
    "web/scripts/responses-mongo-replay.mjs",
    "web/src/api-client/command-stream-input.ts",
    "web/src/api-client/config.ts",
    "web/src/api-client/errors.ts",
    "web/src/api-client/http-problem.ts",
    "web/src/api-client/http.ts",
    "web/src/api-client/resources.ts",
    "web/src/api-client/responses-v2.ts",
    "web/src/api-client/streaming.ts",
})
WEB_SCREENSHOT_WORKFLOWS = frozenset({
    ".github/workflows/ci-web.yml",
    ".github/workflows/ci-web-required.yml",
    ".github/workflows/ci-web-journeys.yml",
    ".github/workflows/ci-web-screenshots.yml",
})
PUBLIC_CONTRACT_FIXTURES = "api/crates/layer1-public/tests/fixtures/public-contract/"


def closure(seeds, edges):
    result = set(seeds)
    pending = list(seeds)
    while pending:
        for name in edges[pending.pop()] - result:
            result.add(name)
            pending.append(name)
    return result


class Workspace:
    def __init__(self, metadata, root):
        root = Path(root).resolve()
        if Path(metadata["workspace_root"]).resolve() != root / "api":
            raise ValueError("unexpected workspace root")
        packages = metadata["packages"]
        if {p["id"] for p in packages} != set(metadata["workspace_members"]):
            raise ValueError("incomplete workspace metadata")
        self.names = {p["name"] for p in packages}
        runtime = RUNTIME_PACKAGES & self.names
        self.shared = (SHARED - RUNTIME_PACKAGES) | runtime
        if (len(runtime) != 1 or len(self.names) != len(packages)
                or not (AM | EG | self.shared) <= self.names):
            raise ValueError("missing or ambiguous package ownership")
        self.runtime = next(iter(runtime))
        if any(not re.fullmatch(r"[A-Za-z0-9_-]+", name) for name in self.names):
            raise ValueError("invalid package name")
        self.directories = {}
        self.build_scripts = {}
        for p in packages:
            manifest = Path(p["manifest_path"]).resolve()
            if manifest.name != "Cargo.toml":
                raise ValueError("invalid package manifest")
            relative = manifest.parent.relative_to(root).as_posix()
            if not relative.startswith("api/") or relative in self.directories:
                raise ValueError("ambiguous package directory")
            self.directories[relative] = p["name"]
            self.build_scripts[relative] = {
                Path(target["src_path"]).resolve().relative_to(root).as_posix()
                for target in p.get("targets", []) if "custom-build" in target["kind"]
            }
        by_path = {str((root / path).resolve()): name
                   for path, name in self.directories.items()}
        self.dependencies = {name: set() for name in self.names}
        self.reverse = {name: set() for name in self.names}
        self.production = {name: set() for name in self.names}
        for p in packages:
            # no-deps metadata retains path and dependency kind, including renamed,
            # optional, target-specific, build and dev workspace dependencies.
            for dep in p["dependencies"]:
                if dep.get("path") is None:
                    continue
                target = by_path.get(str(Path(dep["path"]).resolve()))
                if target is None:
                    raise ValueError("unclassified local dependency")
                self.dependencies[p["name"]].add(target)
                if dep.get("kind") != "dev":
                    self.production[p["name"]].add(target)
                self.reverse[target].add(p["name"])
        eg_roots = EG | {name for name in self.names - self.shared if name.startswith("cmaeg-")}
        am_roots = AM | self.shared | (AM_OPTIONAL & self.names)
        # Do not traverse through EG (e.g., via cma's dev-dependency on cmaeg) when
        # computing AM package ownership; EG-only subcrates belong to the eg track.
        am_dependencies = {
            name: deps - eg_roots for name, deps in self.dependencies.items()
            if name not in eg_roots
        }
        self.owned = {
            "am": closure(am_roots, am_dependencies),
            "eg": closure(eg_roots, self.dependencies) | {"cmaeg-core", "cma-service-auth", "cma-allocator-qualification"},
        }
        if self.owned["am"] | self.owned["eg"] != self.names:
            raise ValueError("workspace package has no product owner")

    def package_for_path(self, path):
        if path in RUNTIME_RECIPE_FILES or path.startswith(RUNTIME_RECIPE_DIRECTORIES):
            return self.runtime
        return next((name for directory, name in self.directories.items()
                     if path == directory or path.startswith(directory + "/")), None)

    def affected(self, path):
        owner = self.package_for_path(path)
        if owner is None:
            raise ValueError("unclassified workspace path")
        return closure({owner}, self.reverse)


def select(paths, workspace=None, force_all=False):
    shared = workspace.shared if workspace is not None else SHARED
    selected, affected, reasons = set(), set(), []
    if force_all:
        selected.update(TRACKS)
        reasons.append("all-tracks-event-or-uncertain-diff")
    for path in paths:
        parts = PurePosixPath(path).parts
        if not path or path.startswith("/") or ".." in parts:
            raise ValueError("invalid changed path")
        if path.startswith(PUBLIC_CONTRACT_FIXTURES):
            selected.add("web")
            reasons.append("web-screenshot-fixtures")
        if path in WEB_SCREENSHOT_WORKFLOWS:
            selected.add("web")
            reasons.append("web-screenshot-workflow")
        elif path.startswith(".github/workflows/"):
            reasons.append("workflow-repo-only")
        elif path in BUILD_OWNERS:
            selected.update(BUILD_OWNERS[path])
            reasons.append("component-build-recipe")
        elif path.startswith("api/crates/cmaeg/assets/docs/"):
            selected.update({"eg", "web"})
            reasons.append("gateway-and-web-documentation-assets")
        elif path.startswith("web/"):
            selected.add("web")
            reasons.append("web-source")
            if path.startswith("web/src/api-client/responses-v2/") or path in RESPONSES_REPLAY_INPUTS:
                selected.add("am")
                reasons.append("web-sdk-mongo-contract")
        elif path in {"api/Cargo.toml", "api/Cargo.lock", "api/rust-toolchain.toml"} or path.startswith("api/.cargo/"):
            selected.update({"am", "eg"})
            affected.update(shared)
            reasons.append("workspace-configuration")
        elif path.startswith("api/crates/") and workspace is not None:
            try:
                changed = workspace.affected(path)
            except ValueError:
                selected.update(TRACKS)
                reasons.append("unclassified-workspace-path")
                continue
            affected.update(changed)
            if changed & (AM | shared):
                selected.add("am")
            if changed & (EG | shared):
                selected.add("eg")
            # A new package inherits its product ownership from the graph.
            for track, owned in workspace.owned.items():
                if changed & (owned - AM - EG - shared):
                    selected.add(track)
            reasons.append("workspace-reverse-dependencies")
        else:
            selected.update(TRACKS)
            reasons.append("shared-or-unclassified-path")
    result = {track: track in selected for track in TRACKS}
    result.update(repo=True, reasons=sorted(set(reasons)), affected=sorted(affected))
    for track in ("am", "eg"):
        if not result[track]:
            packages = []
        elif workspace is None:
            # Unknown graph must broaden test coverage as well as job selection.
            packages = ["*"]
        else:
            extra = shared if force_all or selected == TRACKS else affected & shared
            packages = sorted(workspace.owned[track] | extra)
        result[track + "_packages"] = packages
    return result
