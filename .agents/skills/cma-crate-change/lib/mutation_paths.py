"""Bind mutation inputs and receipts to Cargo workspace members."""
from dataclasses import dataclass
import os
from pathlib import Path

from refusals import require


def safe_path(text):
    return (isinstance(text, str) and text and "\\" not in text
            and all(part not in ("", ".", "..") for part in text.split("/"))
            and not any(ord(char) < 32 for char in text))


@dataclass(frozen=True)
class Package:
    workspace: Path
    name: str
    relative: Path
    nested: tuple[Path, ...]

    @property
    def directory(self):
        return self.workspace / self.relative

    def owns(self, file):
        if not safe_path(file):
            return False
        path = Path(file)
        return (path.is_relative_to(self.relative)
                and not any(path.is_relative_to(child) for child in self.nested))

    def contains(self, file, subdirectory):
        return self.owns(file) and (self.relative / subdirectory) in Path(file).parents

    def is_confined(self, file):
        if not self.owns(file):
            return False
        path = self.workspace / file
        return path.resolve() == path

    def rust_sources(self):
        start = self.directory / "src"
        children = {self.workspace / child for child in self.nested}
        if start in children:
            return
        require(start.resolve() == start, "MUT-SETUP",
                f"{self.name}: Rust inputs must be inside their package without symlinks")
        for directory, directories, files in os.walk(start):
            root = Path(directory)
            directories[:] = sorted(name for name in directories if root / name not in children)
            for name in sorted(files):
                path = root / name
                if name.endswith(".rs") and path.is_file():
                    require(self.is_confined(path.relative_to(self.workspace).as_posix()), "MUT-SETUP",
                            f"{self.name}: Rust input must be inside its package without symlinks")
                    yield path


def workspace_packages(workspace, members):
    workspace = workspace.resolve()
    directories = {}
    for name, member in members.items():
        manifest = Path(member["manifest_path"])
        directory = manifest.parent.resolve()
        require(member["name"] == name and manifest.name == "Cargo.toml"
                and manifest.resolve() == directory / "Cargo.toml"
                and directory.is_relative_to(workspace),
                "MUT-SETUP", f"{name}: invalid workspace package manifest")
        directories[name] = directory.relative_to(workspace)
    require(len(set(directories.values())) == len(directories),
            "MUT-SETUP", "workspace packages must have distinct manifest directories")
    ordered = sorted(directories.values())
    return {
        name: Package(workspace, name, directory, tuple(
            other for other in ordered if directory in other.parents
        ))
        for name, directory in directories.items()
    }
