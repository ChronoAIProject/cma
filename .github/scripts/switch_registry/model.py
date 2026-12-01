"""Evidence shared by the source scanners and registry validator."""

import re
from dataclasses import dataclass
from pathlib import Path

KEY = re.compile(r"[A-Z][A-Z0-9_]{1,95}")
SWITCH = re.compile(r"(?:CHRONO|CMAEG|CMA|VITE)_[A-Z0-9_]+_(?:ENABLED|REQUIRED)")
BUILD_GATE = re.compile(r"(?:VITE_[A-Z0-9_]+|CHRONO_WEB_[A-Z0-9_]+)")
IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


@dataclass(frozen=True)
class Site:
    path: str
    symbol: str

    def json(self):
        return {"path": self.path, "symbol": self.symbol}


@dataclass(frozen=True)
class Read:
    key: str
    site: Site
    line: int
    surface: str
    kind: str | None = None
    default: bool | int | str | None = None
    test: bool = False
    dependencies: tuple[str, ...] | None = None
    runtime: tuple[str, str] | None = None
    allowed: tuple[str, ...] | None = None


@dataclass(frozen=True)
class Unresolved:
    site: Site
    line: int
    fingerprint: str
    keys: tuple[str, ...] | None = None
    dispatch_digest: str | None = None


@dataclass(frozen=True)
class Scan:
    reads: list[Read]
    unresolved: list[Unresolved]
    legacy_scope_digest: str | None = None


def source_files(root, directory, suffixes):
    return sorted(
        file
        for file in (root / directory).rglob("*")
        if file.suffix in suffixes
        and file.is_file()
        and not {"node_modules", "dist", "target", ".git"}.intersection(
            file.relative_to(Path(root) / directory).parts
        )
    )


def symbol(node):
    current = node
    while current is not None:
        if current.type in {
            "function_item",
            "function_declaration",
            "method_definition",
            "const_item",
            "static_item",
            "variable_declarator",
            "macro_definition",
        }:
            name = current.child_by_field_name("name")
            if name is not None and IDENTIFIER.fullmatch(name.text.decode()):
                return name.text.decode()
        if current.type == "macro_invocation":
            name = current.child_by_field_name("macro")
            return name.text.decode().rsplit("::", 1)[-1]
        current = current.parent
    return "module"
