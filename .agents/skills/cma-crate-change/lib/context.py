"""Repository paths and bounded tool invocation shared by the commands."""

from contextlib import contextmanager
from dataclasses import dataclass
import json
import os
from pathlib import Path
import subprocess
import sys

from refusals import Refusal, require
from tool_pins import pin_id


@dataclass(frozen=True)
class Checkout:
    skill: Path

    @property
    def root(self):
        return self.skill.parents[2]

    @property
    def api(self):
        return self.root / "api"

    @property
    def tools(self):
        return self.api / "target" / "cma-crate-change" / "tools"

    def environment(self, installed=None):
        env = os.environ.copy()
        env["RUST_MIN_STACK"] = "33554432"
        if installed is None:
            ready = self.tools / "setup-complete"
            installed = ready.is_file() and ready.read_text().strip() == pin_id()
        if installed:
            env.update(CARGO_HOME=str(self.tools / "cargo"), RUSTUP_HOME=str(self.tools / "rustup"),
                       VERUS=str(self.tools / "verus/verus"), VERUS_Z3_PATH=str(self.tools / "verus/z3"),
                       JAVA=str(self.tools / "bin/java"), TLA2TOOLS=str(self.tools / "downloads/tla2tools.jar"))
            env["PATH"] = os.pathsep.join((str(self.tools / "bin"), env.get("PATH", "")))
            env.pop("RUSTUP_TOOLCHAIN", None)
        env.setdefault("CARGO_TARGET_DIR", str(self.api / "target" / "cma-crate-change" / "build"))
        return env

    @contextmanager
    def activated(self, installed=None):
        old_env = os.environ.copy()
        old_dir = Path.cwd()
        active = self.environment(installed=installed)
        os.environ.clear()
        os.environ.update(active)
        os.chdir(self.api)
        try:
            yield
        finally:
            os.chdir(old_dir)
            os.environ.clear()
            os.environ.update(old_env)

    def command(self, argv, *, cwd=None, env=None, capture=False, timeout=120, check=True, stderr=None, text=True):
        return subprocess.run(argv, cwd=cwd or self.api, env=env or self.environment(),
                              check=check, text=text, timeout=timeout,
                              stdout=subprocess.PIPE if capture else sys.stderr, stderr=stderr)

    def cargo(self, *args, **kwargs):
        env = kwargs.get("env") or self.environment()
        return self.command([env.get("CARGO", "cargo"), *args], **kwargs)

    def git(self, *args, **kwargs):
        return self.command(["git", *args], cwd=self.root, capture=True, **kwargs)

    def revision(self, value):
        result = self.git("rev-parse", "--verify", "--end-of-options", value + "^{commit}", check=False)
        require(result.returncode == 0, "BASE-REVISION", f"Cannot resolve {value!r}")
        return result.stdout.strip()

    def tree(self, value):
        result = self.git("rev-parse", "--verify", "--end-of-options", value + "^{tree}", check=False)
        require(result.returncode == 0, "BASE-REVISION", f"Cannot resolve {value!r} to a tree")
        return result.stdout.strip()

    def metadata(self):
        result = self.cargo("metadata", "--locked", "--no-deps", "--format-version", "1", capture=True,
                            check=False)
        require(result.returncode == 0, "BUILD-FAILED", "Cargo could not load workspace metadata")
        data = json.loads(result.stdout)
        ids = set(data["workspace_members"])
        packages = {p["name"]: p for p in data["packages"] if p["id"] in ids}
        require({p["id"] for p in packages.values()} == ids and packages,
                "INPUT-FORMAT", "Incomplete or ambiguous Cargo workspace membership")
        for name, package in packages.items():
            manifest = Path(package["manifest_path"]).resolve()
            if not manifest.is_relative_to(self.api.resolve()):
                raise Refusal("INPUT-FORMAT", f"Package {name} is outside the API workspace")
        return packages
