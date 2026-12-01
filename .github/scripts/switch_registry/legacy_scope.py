"""Invalidate legacy callback evidence when its possible consumers change."""

import hashlib
import json


def fail_on_walk_error(error):
    raise error


def workspace_digest(root):
    """Bind the complete Rust workspace and its file membership.

    Legacy callbacks can cross crate, alias and module boundaries. Until those
    edges are modeled, the reviewed scope is the entire local Rust workspace,
    including manifests, build inputs, shared crates and tests. Only Cargo's
    generated target directory is outside the source scope.
    """
    workspace = root / "api"
    if workspace.is_symlink():
        raise ValueError("symlink in legacy callback source scope")
    members = []
    for directory, directories, files in workspace.walk(on_error=fail_on_walk_error):
        if directory == workspace and "target" in directories:
            directories.remove("target")
        for name in directories + files:
            if (directory / name).is_symlink():
                raise ValueError("symlink in legacy callback source scope")
        for name in files:
            file = directory / name
            if not file.is_file():
                raise ValueError("nonregular legacy callback source input")
            members.append(
                (
                    file.relative_to(root).as_posix(),
                    hashlib.sha256(file.read_bytes()).hexdigest(),
                )
            )
    return hashlib.sha256(json.dumps(sorted(members)).encode()).hexdigest()
