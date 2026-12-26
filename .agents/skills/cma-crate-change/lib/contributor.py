"""Read charter data and create proof and crate templates."""

import re
from pathlib import Path

import charter
from refusals import Refusal, require

PACKAGE = re.compile(r"[a-z][a-z0-9]*(?:[-_][a-z0-9]+)*")
IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")


def package(checkout, name):
    packages = checkout.metadata()
    require(name in packages, "CLI-OPTIONS", f"Unknown workspace package {name!r}")
    return packages, packages[name]


def declaration(checkout, name, caller=None, clients=False):
    packages, target = package(checkout, name)
    data = charter.facts(target)
    require(data and not charter.validate(name, data, packages), "CHAR-DECLARATION",
            f"{name} has a missing or invalid charter")
    sections = ("use_when", "do_not_use_when") if clients else charter.SECTIONS
    if caller is not None:
        require(not data.get("draft"), "CHAR-DECLARATION", f"{name} has no reviewed caller rules yet")
        require(caller in packages and caller != name, "CLI-OPTIONS", f"Unknown or self caller {caller!r}")
        allow = {crate for row in data.get("use_when", []) for crate in row.get("crates", [])}
        alternatives = sorted({crate for row in data.get("do_not_use_when", []) for crate in row.get("instead", [])})
        require(caller in allow, "CHAR-CALLER", f"{caller} cannot call {name}. Alternatives: {', '.join(alternatives)}")
    notes = [f"{name}  {data['side']} / {data['layer']} / {data['role']}"]
    if data.get("draft"):
        notes.append("Draft charter. Complete all four sections before using it to approve placement.")
    return "\n".join([*notes, *charter.describe(data, sections)])


def write_new(root, files):
    for path in files:
        require(path.resolve().is_relative_to(root.resolve()) and not path.exists() and not path.is_symlink(),
                "SCAFFOLD-CONFLICT", f"Cannot create {path.relative_to(root)}")
    written = []
    try:
        for path, content in files.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("x", encoding="utf-8") as output:
                written.append(path)
                output.write(content)
    except OSError as error:
        for path in reversed(written):
            path.unlink()
        raise Refusal("SCAFFOLD-CONFLICT", str(error)) from error
    return [path.relative_to(root).as_posix() for path in files]


def scaffold_crate(checkout, name):
    require(PACKAGE.fullmatch(name), "SCAFFOLD-IDENTITY", f"Invalid package name {name!r}")
    root = checkout.api / "crates" / name
    require(not root.exists() and not root.is_symlink(), "SCAFFOLD-CONFLICT", f"{root.name} already exists")
    manifest = f'''[package]
name = "{name}"
version.workspace = true
edition.workspace = true
license.workspace = true
publish.workspace = true

[package.metadata.cma]
side = "REPLACE_WITH_SIDE"
layer = "REPLACE_WITH_LAYER"
role = "REPLACE_WITH_ROLE"
draft = false

[[package.metadata.cma.does]]
check = "exports"
text = "Describe the responsibility."
items = []

[[package.metadata.cma.does_not]]
check = "person"
text = "Name the work that belongs in another crate."

[[package.metadata.cma.use_when]]
check = "callers"
text = "Only the listed crates can depend on this crate."
crates = []

[[package.metadata.cma.use_when]]
check = "person"
text = "Name the callers' use case."

[[package.metadata.cma.do_not_use_when]]
check = "other_callers"
text = "Name the owning alternatives for all other callers."
instead = []

[[package.metadata.cma.do_not_use_when]]
check = "person"
text = "Name a purpose that belongs in another crate."
instead = []
'''
    files = {
        root / "Cargo.toml": manifest,
        root / "src/lib.rs": "//! State the crate's role and link its public contract.\n",
        root / "formal/client/client.rs": "// Add independent assertions that call each proved function.\n",
    }
    return write_new(checkout.root, files)


def scaffold_function(checkout, name, identity, control):
    _, package_info = package(checkout, name)
    target = Path(package_info["manifest_path"]).parent
    # Keep the opaque compiler identity in the stubs. The control key is the filename.
    require(identity and not any(ord(char) < 32 for char in identity),
            "SCAFFOLD-IDENTITY", "Use the full compiler function identity")
    key = control or identity.rsplit("::", 1)[-1]
    require(IDENTIFIER.fullmatch(key), "SCAFFOLD-IDENTITY", "Supply a Rust identifier with --control")
    bit = f"{key}_spec"
    files = {
        target / "src" / f"{bit}.rs": (f"//! Statement for `{identity}`.\n"
                                     "// Write the rule in terms of inputs before writing the predicate.\n"
                                     "// Wire the statement to the function's verus_spec attribute.\n"),
        target / "formal/negative" / f"{key}-body.patch": (
            f"TODO: Change only the body of {identity} and require its registered postcondition to fail.\n"),
        target / "formal/negative" / f"{key}-definition.patch": (
            f"TODO: Change only {bit} and require the named client assertion to fail.\n"),
        target / "tests" / f"{key}.rs": (f"//! Boundary test for `{identity}`.\n\n"
                                        f"#[test]\nfn {key}_contract() {{\n"
                                        '    todo!("Call the public API and assert independent outcomes");\n}\n'),
    }
    return write_new(checkout.root, files)
