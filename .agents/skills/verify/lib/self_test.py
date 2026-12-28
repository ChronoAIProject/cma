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

from charter import policy
from context import Checkout
from refusals import require

EXAMPLES = re.compile(r"^```sh\n# example: ([a-z0-9-]+)\n(.*?)^```", re.M | re.S)


def write(root, path, text):
    file = root / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


def create_fixture(source, root, services):
    location = source.skill.relative_to(source.root)
    skill = root / location
    shutil.copytree(source.skill.parent, skill.parent, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    tools = root / "api/target/openchrono/tools"
    tools.parent.mkdir(parents=True)
    tools.symlink_to(source.tools, target_is_directory=True)
    shutil.copyfile(source.api / "deny.toml", root / "api/deny.toml")
    write(root, ".gitignore", "/api/target/\n")
    write(root, "api/Cargo.toml", f'''[workspace]
resolver = "2"
members = ["crates/counter", "crates/user", "crates/north", "crates/south"]

[workspace.metadata.cma.charter]
services = {json.dumps(services)}
layers = ["helper", "binary"]
forbidden = ["north", "south"]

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
name = "north"
version = "0.1.0"

[[package]]
name = "south"
version = "0.1.0"

[[package]]
name = "user"
version = "0.1.0"
dependencies = ["counter"]
''')
    descriptions = {"counter": (["value", "COUNT"], '["user"]'), "user": (["count"], '[]')}
    for name, (exports, callers) in descriptions.items():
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
layer = "{'binary' if name == 'user' else 'helper'}"
role = "kit"
draft = false

[[package.metadata.cma.does]]
check = "exports"
text = "Carry counter values."
items = {json.dumps(exports)}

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
    for name, side in zip(("north", "south"), services, strict=True):
        write(root, f"api/crates/{name}/Cargo.toml", f'''[package]
name = "{name}"
version.workspace = true
edition.workspace = true
license.workspace = true
publish.workspace = true

[package.metadata.cma]
side = "{side}"
layer = "binary"
role = "executable"
draft = false

[[package.metadata.cma.does]]
check = "person"
text = "Start the fixture's executable."

[[package.metadata.cma.does_not]]
check = "person"
text = "Avoid storage decisions."

[[package.metadata.cma.use_when]]
check = "callers"
text = "This entry has no direct library callers."
crates = []

[[package.metadata.cma.use_when]]
check = "person"
text = "Run the fixture executable."

[[package.metadata.cma.do_not_use_when]]
check = "other_callers"
text = "Use the counter library for values."
instead = ["counter"]

[[package.metadata.cma.do_not_use_when]]
check = "person"
text = "Put reusable values in the counter library."
instead = ["counter"]
''')
        write(root, f"api/crates/{name}/src/main.rs", "// formal: no decision — Start the example process.\nfn main() {}\n")
    write(root, "api/crates/counter/formal/obligations.tsv",
          "function\tkind\tstatus\tdecision\treason\tcategory\tlink\n"
          "value\tno decision\tno decision\tCarry the input unchanged.\t"
          "A direct projection.\tprojection\tcarries_value\n")
    write(root, "api/crates/counter/src/lib.rs", '''pub const COUNT: u8 = 7;

/// formal: no decision — Carry the input unchanged.
pub fn value(input: u8) -> u8 {
    input
}
''')
    write(root, "api/crates/user/src/lib.rs", '''/// formal: no decision — Carry the counter value through the caller.
pub fn count() -> u8 {
    counter::COUNT
}
''')
    write(root, "api/crates/counter/tests/boundary.rs", '''#[test]
fn carries_value() {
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
    assert_eq!(counter::value(user::count()), 7);
}
''')
    write(root, "api/crates/counter/tests/revisions.rs", '''#![cfg(feature = "model-locks")]

use std::sync::atomic::{AtomicU8, Ordering};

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
    write(root, "api/formal/models.json", '{"version":1,"models":{}}\n')
    write(root, "api/formal/checks.json", '{"schema":1,"checks":[],"requirements":[]}\n')
    write(root, "api/formal/product-inputs.json", '{"shared_paths":[],"test_programs":[],"image_packages":{}}\n')
    write(root, "api/formal/accepted.tsv",
          "crate\tboundary-test\tproved\tmodels\n"
          "counter\tcargo nextest run -p counter --test boundary --locked\t0\t-\n")
    architecture_fixture(source, root, services)
    git = ["git", "-C", root]
    subprocess.run([*git, "init", "-q"], check=True, timeout=30)
    paths = [path.relative_to(root).as_posix() for path in root.rglob("*")
             if path.is_file() and not path.is_relative_to(root / ".git") and not path.is_relative_to(root / "api/target")]
    subprocess.run([*git, "add", "--", *sorted(paths)], check=True, timeout=30)
    subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                    "-c", "commit.gpgSign=false", "commit", "--quiet", "-m", "Set fixture base"], check=True, timeout=30)
    return Checkout(skill)


def example_commands(checkout):
    files = [checkout.skill / "SKILL.md", checkout.skill.parent / "implement/SKILL.md",
             *sorted((checkout.skill / "references").glob("*.md"))]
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
    planned = tests.countTestCases()
    require(planned > 0, "SELF-TEST", "No skill unit tests were discovered")
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(tests)
    require(result.wasSuccessful(), "SELF-TEST", "A skill unit test failed")
    require(result.testsRun == planned, "SELF-TEST",
            f"Ran {result.testsRun} of {planned} skill unit tests")
    incomplete = [str(test) for test, _ in result.skipped + result.expectedFailures]
    require(not incomplete, "SELF-TEST", f"Skill tests without a pass: {', '.join(incomplete)}")
    examples = example_commands(source)
    with TemporaryDirectory(prefix="cma-skill-") as work:
        fixture = create_fixture(source, Path(work), policy(source.metadata())["services"][:2])
        env = fixture.environment()
        env.update(base="HEAD", package="counter", caller="user", function="next_value",
                   control="next_value", new_package="extra-counter", NEXTEST_TEST_THREADS="1",
                   RUST_TEST_THREADS="1", RUSTC_WRAPPER="", RUSTC_WORKSPACE_WRAPPER="",
                   CARGO_TARGET_DIR=str(fixture.api / "target/build"))
        env["review_file"] = str(fixture.api / "target" / "independent-review.json")
        command = fixture.skill / "verify"
        check_external_call(fixture, command, env)
        execute(fixture, f'"{command}" check --base "$base" --phase proofs --write --json', 0, env, '"status": "passed"')
        subprocess.run(["git", "-C", fixture.root, "add", "--", *(str(path.relative_to(fixture.root))
                         for path in sorted(fixture.api.glob("crates/*/formal/coverage.tsv")))], check=True, timeout=30)
        subprocess.run(["git", "-C", fixture.root, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                        "-c", "commit.gpgSign=false", "commit", "-qm", "Pin fixture coverage"], check=True, timeout=30)
        expected = {"setup": (0, None), "charter": (0, None), "plan": (0, None),
                    "scaffold-function": (0, None), "scaffold-crate": (0, None),
                    "check": (0, None), "check-write": (0, None),
                    "implement": (0, '"qualification": "comparison"'),
                    "push": (0, None), "acceptance": (0, None),
                    "dependency-policy": (0, None), "explain": (0, "INV-UNMARKED")}
        require(set(examples) == set(expected), "SELF-TEST", "Update expected outcomes for the documented commands")
        write(fixture.root, "api/target/independent-review.json", json.dumps({
            "schema": 1, "crate": "counter", "revision": fixture.revision("HEAD"), "reviewer": "Fixture reviewer",
            "hand_edits": [{"function": "value", "description": "Return a different value", "test": "carries_value", "outcome": "caught"}],
        }))
        for label in (name for name in examples if not name.startswith("scaffold-")):
            status, code = expected[label]
            execute(fixture, examples[label], status, env, code)
            print(f"Example {label} exited {status}", flush=True)
        execute(fixture, f'"{command}" check --accept --crate "$package" --json',
                1, env, "ACCEPT-REVIEW")
        caller = f'"{command}" who-may-use --crate "$package" --caller'
        execute(fixture, f'{caller} "$caller"', 0, env, "Use when")
        execute(fixture, f'{caller} north', 1, env, "CHAR-CALLER")
        finish = fixture.skill.parent / "implement/implement"
        execute(fixture, f'"{finish}" --accept --crate "$package" --json', 1, env, "ACCEPT-REVIEW")
        receipt_fixture(fixture, command, env)
        verify_comparison(source, fixture, command, env)
        for label in (name for name in examples if name.startswith("scaffold-")):
            status, code = expected[label]
            execute(fixture, examples[label], status, env, code)
            print(f"Example {label} exited {status}", flush=True)
        boundary = fixture.api / "crates/counter/tests/boundary.rs"
        stub = boundary.read_text(encoding="utf-8")
        completed = stub.replace('todo!("Call the public API and assert independent outcomes");',
                                 'assert_eq!(counter::value(7), 7);')
        require(stub != completed, "SELF-TEST", "Scaffolding must add a boundary test case")
        boundary.write_text(completed, encoding="utf-8")
        execute(fixture, 'cd api && "${CARGO:-cargo}" nextest run --locked -p counter --test boundary '
                '-E "test(=next_value_contract)" --no-tests=fail', 0, env, "next_value_contract")


def check_external_call(fixture, command, env):
    """The external function body is unavailable in the caller's compiler inventory."""
    caller = fixture.api / "crates/user/src/lib.rs"
    original = caller.read_text(encoding="utf-8")
    changed = original.replace("counter::COUNT", "counter::value(7)")
    require(changed != original, "SELF-TEST", "Missing cross-package reference")
    try:
        caller.write_text(changed, encoding="utf-8")
        result = execute(fixture, f'"{command}" check --base "$base" --phase proofs --json',
                         1, env, "INV-CALL")
        errors = json.loads(result.stdout)["refusals"]
        require(len(errors) == 1 and errors[0]["code"] == "INV-CALL"
                and "count (lib.rs)" in errors[0]["detail"],
                "SELF-TEST", f"Unexpected external call diagnosis: {errors}")
    finally:
        caller.write_text(original, encoding="utf-8")


def receipt_fixture(fixture, command, env):
    import nextest_evidence
    from refusals import Refusal

    (fixture.api / "crates/counter/formal").mkdir(exist_ok=True)
    example = (fixture.skill / "references/technologies.md").read_text(encoding="utf-8")
    data = json.loads(re.search(r"```json\n(.*?)\n```", example, re.S)[1])
    registration = fixture.api / "crates/counter/formal/checks.json"
    registration.write_text(json.dumps(data), encoding="utf-8")
    lock = f'"{command}" check --base "$base" --phase locks --json'
    result = execute(fixture, lock, 0, env)
    phase, = (item for item in json.loads(result.stdout)["phases"] if item["id"] == "locks")
    receipt, = phase["evidence"]["suites"]
    require(receipt == {"id": data["checks"][0]["id"], "package": "counter", "target": "revisions",
                        "features": ["model-locks"], "tests": ["two_writers"],
                        "controls": ["detect_out_of_order_store"]},
            "SELF-TEST", f"Wrong passing lock receipt: {receipt}")
    data["checks"][0]["features"] = []
    registration.write_text(json.dumps(data), encoding="utf-8")
    execute(fixture, lock, 1, env, "SUITE-FAILED")
    data["checks"][0]["features"] = ["model-locks"]
    data["checks"][0]["controls"] = ["absent_control"]
    registration.write_text(json.dumps(data), encoding="utf-8")
    execute(fixture, lock, 1, env, "SUITE-FAILED")
    data["checks"][0]["controls"] = ["detect_out_of_order_store"]
    registration.write_text(json.dumps(data), encoding="utf-8")
    cargo_env = {key: env[key] for key in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER")}
    with fixture.activated(), patch.dict(os.environ, cargo_env):
        def run(target, names, features=()):
            return nextest_evidence.ListOrRun(fixture, "counter", target).run(set(names), exact=True, features=features)
        require(run("boundary", ["carries_value"]) == {"carries_value"}, "SELF-TEST", "Missing boundary receipt")
        require(run("other", ["carries_value"]) == {"carries_value"}, "SELF-TEST", "Missing duplicate-name control")
        boundary = fixture.api / "crates/counter/tests/boundary.rs"
        original = boundary.read_text(encoding="utf-8")
        boundary.write_text(original + '\n#[test]\n#[ignore = "receipt fixture"]\nfn ignored_value() {}\n',
                            encoding="utf-8")
        try:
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
        finally:
            boundary.write_text(original, encoding="utf-8")


def architecture_fixture(source, root, services):
    ci = Path(".github/cma-ci")
    shutil.copytree(source.root / ci, root / ci,
                    ignore=shutil.ignore_patterns("target", "__pycache__"))
    write(root, ci / "policy/architecture.toml", f"""schema_version = 1
runtime_wire = []
isolated_services = []
schema_prefixes = []
[services]
"{services[0]}" = {{ direct_edge_rule = "helper-edge" }}
"{services[1]}" = {{ direct_edge_rule = "helper-edge" }}
[directions]
helper = []
binary = ["helper"]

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
layer = "binary"
allow = ["counter"]

[[packages]]
id = "north"
name = "north"
manifest = "api/crates/north/Cargo.toml"
service = "{services[0]}"
layer = "binary"
allow = []

[[packages]]
id = "south"
name = "south"
manifest = "api/crates/south/Cargo.toml"
service = "{services[1]}"
layer = "binary"
allow = []
""")


def verify_comparison(source, fixture, command, env):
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
    policy = fixture.root / ".github/cma-ci/policy/architecture.toml"
    original = policy.read_text()
    policy.write_text(original.replace('service = "tool"\nlayer = "binary"', 'service = "tool"\nlayer = "helper"'))
    user = fixture.api / "crates/user/Cargo.toml"
    user.write_text(user.read_text().replace('layer = "binary"', 'layer = "helper"'))
    result = execute(fixture, check, 1, env, "BOUNDARY-DIRECTION")
    require("layer-direction" in result.stdout and json.loads(result.stdout)["review"],
            "SELF-TEST", "A direction failure must retain the charter review")
    reported = json.loads(result.stdout)
    statuses = {phase["id"]: phase["status"] for phase in reported["phases"] if phase["required"]}
    require(reported["status"] == "failed" and statuses.get("boundaries") == "failed"
            and statuses.get("product") == "passed"
            and all(status == "passed" for key, status in statuses.items() if key != "boundaries"),
            "SELF-TEST", f"Expected a boundary refusal and independent check results: {statuses}")
    print("Complete comparison passed; charter review exited 3; a same-layer edge exited 1", flush=True)
