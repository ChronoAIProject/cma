"""Exercise the public examples and validation controls in disposable workspaces."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch
import unittest

from context import Checkout
from refusals import require

EXAMPLES = re.compile(r"^```sh\n# example: ([a-z0-9-]+)\n(.*?)^```", re.M | re.S)


def write(root, path, text):
    file = root / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


def create_fixture(source, root):
    location = source.skill.relative_to(source.root)
    skill = root / location
    shutil.copytree(source.skill, skill, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    tools = root / "api/target/cma-crate-change/tools"
    tools.parent.mkdir(parents=True)
    tools.symlink_to(source.tools, target_is_directory=True)
    write(root, ".gitignore", "/api/target/\n")
    write(root, "api/Cargo.toml", '''[workspace]
resolver = "2"
members = ["crates/counter", "crates/user"]

[workspace.package]
version = "0.1.0"
edition = "2021"
license = "Apache-2.0"
publish = false
''')
    write(root, "api/Cargo.lock", '''version = 4

[[package]]
name = "counter"
version = "0.1.0"

[[package]]
name = "user"
version = "0.1.0"
dependencies = ["counter"]
''')
    descriptions = {"counter": ("value", '["user"]'), "user": ("count", '[]')}
    for name, (export, callers) in descriptions.items():
        dependencies = '\n[dependencies]\ncounter = { path = "../counter" }\n' if name == "user" else ''
        write(root, f"api/crates/{name}/Cargo.toml", f'''[package]
name = "{name}"
version.workspace = true
edition.workspace = true
license.workspace = true
publish.workspace = true
{dependencies}
[features]
model-locks = []

[package.metadata.cma]
side = "tooling"
layer = "helper"
role = "kit"
draft = false

[[package.metadata.cma.does]]
check = "exports"
text = "Carry counter values."
items = ["{export}"]

[[package.metadata.cma.does_not]]
check = "person"
text = "Avoid storage decisions."

[[package.metadata.cma.use_when]]
check = "callers"
text = "Only the listed callers use these values."
crates = {callers}

[[package.metadata.cma.use_when]]
check = "person"
text = "Return a value for the caller."

[[package.metadata.cma.do_not_use_when]]
check = "other_callers"
text = "Use the owner's entry for this operation."
instead = ["{'user' if name == 'counter' else 'counter'}"]

[[package.metadata.cma.do_not_use_when]]
check = "person"
text = "Place persistence at the declared owner."
instead = ["{'user' if name == 'counter' else 'counter'}"]
''')
    write(root, "api/crates/counter/src/lib.rs", '''/// formal: no decision — Carry the input unchanged.
pub fn value(input: u8) -> u8 {
    input
}
''')
    write(root, "api/crates/user/src/lib.rs", '''/// formal: no decision — Carry the counter value through the caller.
pub fn count() -> u8 {
    counter::value(7)
}
''')
    write(root, "api/crates/counter/tests/boundary.rs", '''#[test]
fn carries_value() {
    assert_eq!(counter::value(7), 7);
}

#[test]
#[ignore = "receipt fixture"]
fn ignored_value() {
    assert_eq!(counter::value(7), 7);
}
''')
    write(root, "api/crates/counter/tests/other.rs", '''#[test]
fn carries_value() {
    assert_eq!(counter::value(7), 7);
}

#[test]
#[cfg(feature = "model-locks")]
fn failing_example() {
    assert_eq!(counter::value(7), 0);
}
''')
    write(root, "api/crates/user/tests/boundary.rs", '''#[test]
fn carries_value() {
    assert_eq!(user::count(), 7);
}
''')
    write(root, "api/crates/counter/tests/revisions.rs", '''use std::sync::atomic::{AtomicU8, Ordering};

#[test]
fn two_writers() {
    let revision = AtomicU8::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| revision.fetch_max(1, Ordering::SeqCst));
        scope.spawn(|| revision.fetch_max(2, Ordering::SeqCst));
    });
    assert_eq!(revision.load(Ordering::SeqCst), 2);
}

#[test]
fn detect_out_of_order_store() {
    let revision = AtomicU8::new(0);
    let first = revision.load(Ordering::SeqCst);
    let second = revision.load(Ordering::SeqCst);
    assert_eq!((first, second), (0, 0));
    revision.store(2, Ordering::SeqCst);
    revision.store(1, Ordering::SeqCst);
    assert_eq!(revision.load(Ordering::SeqCst), 1);
}
''')
    write(root, location / "data/models.json", '{"version":1,"models":{}}\n')
    write(root, location / "data/checks.json", '{"schema":1,"checks":[],"requirements":[]}\n')
    git = ["git", "-C", root]
    subprocess.run([*git, "init", "-q"], check=True, timeout=30)
    paths = [path.relative_to(root).as_posix() for path in root.rglob("*")
             if path.is_file() and not path.is_relative_to(root / ".git") and not path.is_relative_to(root / "api/target")]
    subprocess.run([*git, "add", "--", *sorted(paths)], check=True, timeout=30)
    subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                    "-c", "commit.gpgSign=false", "commit", "--quiet", "-m", "Set fixture base"], check=True, timeout=30)
    return Checkout(skill)


def example_commands(checkout):
    files = [checkout.skill / "SKILL.md", *sorted((checkout.skill / "references").glob("*.md"))]
    examples = {}
    for path in files:
        source = path.read_text(encoding="utf-8")
        found = EXAMPLES.findall(source)
        require(len(found) == len(re.findall(r"^```(?:sh|bash)\s*$", source, re.M)), "SELF-TEST",
                f"Each shell example in {path.name} needs an example ID")
        for label, script in found:
            require(label not in examples, "SELF-TEST", f"Duplicate command example {label}")
            examples[label] = script
        for link in re.findall(r"\[[^\]]+\]\(([^)#]+)(?:#[^)]*)?\)", source):
            if "://" not in link and not link.startswith("#"):
                require((path.parent / link).is_file(), "SELF-TEST", f"Broken skill link {link} in {path.name}")
    return examples


def execute(checkout, script, expected, env, code=None):
    result = subprocess.run(["sh", "-ec", script], env=env, cwd=checkout.root,
                            capture_output=True, text=True, timeout=1200)
    output = result.stdout + result.stderr
    require(result.returncode == expected and (not code or code in output), "SELF-TEST",
            f"Fixture command expected {expected} {code or ''}, got {result.returncode}\n{script}\n{output}")
    return result


def run(source):
    require((source.tools / "setup-complete").is_file(), "TOOL-PIN", "Run setup before self-test")
    tests = unittest.defaultTestLoader.discover(str(source.skill / "tests"), pattern="test_*.py")
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(tests)
    require(result.wasSuccessful(), "SELF-TEST", "A skill unit test failed")
    examples = example_commands(source)
    with TemporaryDirectory(prefix="cma-skill-") as work:
        fixture = create_fixture(source, Path(work))
        env = fixture.environment()
        env.update(base="HEAD", package="counter", caller="user", function="next_value",
                   control="next_value", new_package="extra-counter", NEXTEST_TEST_THREADS="1",
                   RUST_TEST_THREADS="1", CARGO_TARGET_DIR=str(fixture.api / "target/build"))
        env["review_file"] = str(fixture.root / "independent-review.json")
        command = fixture.skill / "cma-crate-change"
        # The public checkout omissions have their own tests. The fixture uses
        # a deliberately absent architecture policy for the refusal examples.
        expected = {"setup": (0, None), "charter": (0, None), "plan": (0, None),
                    "scaffold-function": (0, None), "scaffold-crate": (0, None),
                    "check": (1, "INPUT-MISSING"), "check-write": (1, "INPUT-MISSING"),
                    "push": (1, "INPUT-MISSING"), "acceptance": (1, "INPUT-MISSING"),
                    "explain": (0, "INV-UNMARKED")}
        require(set(examples) == set(expected), "SELF-TEST", "Update expected outcomes for the documented commands")
        for label in (name for name in examples if not name.startswith("scaffold-")):
            status, code = expected[label]
            execute(fixture, examples[label], status, env, code)
            print(f"Example {label} exited {status}", flush=True)
        receipt_fixture(fixture, command, env)
        verify_comparison(source, fixture, command, env)
        for label in (name for name in examples if name.startswith("scaffold-")):
            status, code = expected[label]
            execute(fixture, examples[label], status, env, code)
            print(f"Example {label} exited {status}", flush=True)


def receipt_fixture(fixture, command, env):
    import nextest_evidence
    from refusals import Refusal

    (fixture.api / "crates/counter/formal").mkdir(exist_ok=True)
    example = (fixture.skill / "references/technologies.md").read_text(encoding="utf-8")
    data = json.loads(re.search(r"```json\n(.*?)\n```", example, re.S)[1])
    registration = fixture.api / "crates/counter/formal/checks.json"
    registration.write_text(json.dumps(data), encoding="utf-8")
    lock = f'"{command}" check --base "$base" --phase locks --json'
    execute(fixture, lock, 0, env, '"detect_out_of_order_store"')
    data["checks"][0]["controls"] = ["absent_control"]
    registration.write_text(json.dumps(data), encoding="utf-8")
    execute(fixture, lock, 1, env, "SUITE-FAILED")
    data["checks"][0]["controls"] = ["detect_out_of_order_store"]
    registration.write_text(json.dumps(data), encoding="utf-8")
    with fixture.activated(), patch.dict(os.environ, {"CARGO_TARGET_DIR": env["CARGO_TARGET_DIR"]}):
        def run(target, names, features=()):
            return nextest_evidence.ListOrRun(fixture, "counter", target).run(set(names), exact=True, features=features)
        require(run("boundary", ["carries_value"]) == {"carries_value"}, "SELF-TEST", "Missing boundary receipt")
        require(run("other", ["carries_value"]) == {"carries_value"}, "SELF-TEST", "Missing duplicate-name control")
        for target, cases, features, expected in (
            ("boundary", ["carries_value", "ignored_value"], (), "BOUNDARY-MISSING"),
            ("boundary", ["does_not_exist"], (), "BOUNDARY-FAILED"),
            ("other", ["failing_example"], ["model-locks"], "BOUNDARY-FAILED"),
        ):
            try:
                run(target, cases, features)
            except Refusal as error:
                require(error.code == expected, "SELF-TEST", f"Wrong nextest refusal: {error.code}")
            else:
                require(False, "SELF-TEST", f"Unexecuted or failed nextest case credited: {cases}")


def verify_comparison(source, fixture, command, env):
    ci = Path(".github/cma-ci")
    shutil.copytree(source.root / ci, fixture.root / ci,
                    ignore=shutil.ignore_patterns("target", "__pycache__"))
    write(fixture.root, ci / "policy/architecture.toml", """schema_version = 1
runtime_wire = []
isolated_services = []
schema_prefixes = []
[directions]
helper = []

[[packages]]
id = "counter"
name = "counter"
manifest = "api/crates/counter/Cargo.toml"
service = "tool"
layer = "helper"
allow = []

[[packages]]
id = "user"
name = "user"
manifest = "api/crates/user/Cargo.toml"
service = "tool"
layer = "helper"
allow = ["counter"]

""")
    execute(fixture, f'"{command}" check --base "$base" --phase proofs --write --json', 0, env, '"status": "passed"')
    check = f'"{command}" check --base "$base" --json'
    execute(fixture, check, 0, env, '"qualification": "comparison"')
    manifest = fixture.api / "crates/counter/Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    updated = text.replace("Carry counter values.", "Carry values for the counter.")
    manifest.write_text(updated, encoding="utf-8")
    result = execute(fixture, check, 3, env, '"label": "boundary-change"')
    review = json.loads(result.stdout)
    require(any(item["kind"] == "charter" for item in review["review"]), "SELF-TEST", "The changed charter was not reported")
    print("Complete comparison passed; a charter edit returned review status 3", flush=True)
