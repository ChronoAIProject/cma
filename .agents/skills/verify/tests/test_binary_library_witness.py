"""Exercise a binary's exact Cargo and rustc library witness end to end."""

import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from audit import audit, local_calls
from cargo_inputs import build
from controls import assertions
from generate import generate
from proof_engine import inspect, verify
from refusals import Refusal
from tool_pins import RUST


LIBRARY = """#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
pub mod selected {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("selection_spec.rs");

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accepted(value, result)))]
    pub fn check(value: u8) -> bool {
        value >= 4
    }
}

pub mod other {
    pub fn check(value: u8) -> bool {
        value >= 5
    }
}
"""
BINARY = """#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

// formal: core — Preserve the selection rule. | selected::check
pub fn right(value: u8) -> bool {
    package_rules::selected::check(value)
}

pub fn wrong_module(value: u8) -> bool {
    package_rules::other::check(value)
}

pub fn wrong_package(value: u8) -> bool {
    other_package::selected::check(value)
}

// formal: no decision — No executable decision.
fn main() {}
"""
CLIENT = """use package_rules::selected::check;
use vstd::prelude::*;

verus! {
pub fn check_selection() {
    let at_limit = check(4);
    assert(at_limit); // checks accepted with check_selection in accepts_limit
}
}
"""


class BinaryLibraryWitnessTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        cls.crate = root / "product"
        files = {
            "Cargo.toml": '[workspace]\nmembers = ["product", "decoy"]\nresolver = "2"\n',
            "product/Cargo.toml": """[package]
name = "witness-product"
version = "0.1.0"
edition = "2021"

[lib]
name = "package_rules"

[[bin]]
name = "package_rules"
path = "src/main.rs"

[dependencies]
other_package = { package = "witness-decoy", path = "../decoy" }
""",
            "product/src/lib.rs": LIBRARY,
            "product/src/selection_spec.rs": """verus! {
pub open spec fn accepted(value: u8, result: bool) -> bool {
    result == (value >= 4)
}
}
""",
            "product/src/main.rs": BINARY,
            "product/formal/client/client.rs": CLIENT,
            "decoy/Cargo.toml": """[package]
name = "witness-decoy"
version = "0.1.0"
edition = "2021"

[lib]
name = "package_rules"
""",
            "decoy/src/lib.rs": "pub mod selected { pub fn check(n: u8) -> bool { n >= 6 } }\n",
        }
        for name, contents in files.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(contents, encoding="utf-8")
        env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST["proof"])
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, env=env, check=True)
        metadata = subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
                                           cwd=root, env=env, text=True)
        member, = (row for row in json.loads(metadata)["packages"] if row["name"] == "witness-product")
        cls.targets = build(member, root, root)
        cls.inventory = inspect(cls.crate, cls.targets)
        cls.claims = assertions(cls.crate / "formal/client")
        cls.rows = generate(cls.crate, cls.inventory, allow_unmarked=True, package_name=member["name"])
        binary, = (target for target in cls.targets if target.kind == "bin")
        cls.prefix = binary.prefix
        library, = (target for target in cls.targets if target.kind == "lib")
        assert library.library_unit is not None and library.library_unit == binary.library_unit

    def test_actual_package_library_call_passes_producer_and_binary_audit(self):
        witness = self.prefix + "right"
        self.assertEqual(local_calls(self.inventory.functions)[witness], ("selected::check",))
        audit(self.inventory, self.rows)
        verify(self.crate, [dict(row) for row in self.rows], self.targets, self.inventory, self.claims)

    def test_same_name_wrong_module_and_same_name_wrong_package_are_refused(self):
        marker = next(row for row in self.rows if row["function"] == self.prefix + "right")
        graph = local_calls(self.inventory.functions)
        for wrong, destination in (("wrong_module", ("other::check",)), ("wrong_package", (None,))):
            with self.subTest(wrong=wrong):
                name = self.prefix + wrong
                self.assertEqual(graph[name], destination)
                rows = [dict(marker, function=name) if row["function"] == name else row for row in self.rows]
                with self.assertRaisesRegex(Refusal, f"{name} has no typed local call path") as error:
                    audit(self.inventory, rows)
                self.assertEqual(error.exception.code, "PROOF-CLAIM")
