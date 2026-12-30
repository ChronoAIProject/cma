"""Check the contributor guide against the CLI, data schemas and tool pins."""

from contextlib import redirect_stderr, redirect_stdout
from dataclasses import fields
from io import StringIO
import json
from pathlib import Path
import re
import shlex
import subprocess
import tomllib
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from urllib.parse import unquote, urlsplit

import cli
from context import Checkout
from model_drift import read_coverage
from model_inputs import load_cases, read_registry
from pipeline import PHASES, plan
from proof_engine import FLAGS
from registered_checks import catalog
from self_test import EXAMPLES, create_fixture, example_commands
from tlc import Result as ModelReceipt
from tool_pins import DATA, RUST, RUSTDOC_JSON, VERSION


ROOT = Path(__file__).resolve().parents[1]
LAUNCHER = ".agents/skills/verify/verify"
FENCES = re.compile(r"^```[^\n]*\n.*?^```[ \t]*$", re.MULTILINE | re.DOTALL)
INLINE_COMMAND = re.compile(
    rf'`(?:"\$tool"|{re.escape(LAUNCHER)}|verify) ([^`\n]+)`'
    r"|`([a-z][\w-]* --[a-z][^`\n]*|explain [^`\n]+)`"
)


def section(markdown, heading, level=2):
    marker = "#" * level
    return markdown.split(f"\n{marker} {heading}\n", 1)[1].split(f"\n{marker} ", 1)[0]


def json_example(markdown):
    example, = re.findall(r"^```json\n(.*?)^```$", markdown, re.M | re.S)
    return example


def version_mentions(markdown, label):
    return set(re.findall(rf"\b{re.escape(label)}\s+(\d[\w.+-]*)\b", markdown))


def table_rows(markdown):
    rows = [line.strip("|").split("|") for line in markdown.splitlines() if line.startswith("|")]
    return [[cell.strip() for cell in row] for row in rows[2:]]


def headings(markdown):
    # The guide uses plain ATX headings and GitHub's generated anchors.
    plain = FENCES.sub("", markdown)
    return {re.sub(r"[^\w -]", "", title.lower()).replace(" ", "-")
            for title in re.findall(r"^#{1,6} +(.+?) *#* *$", plain, re.M)}


class SelectionStarted(Exception):
    """Planning reached checkout metadata after validating the options."""


def stop_at_metadata():
    raise SelectionStarted


class TechnologyGuide(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        paths = [ROOT / "SKILL.md", ROOT.parent / "implement/SKILL.md", *sorted((ROOT / "references").glob("*.md"))]
        cls.documents = {path: path.read_text(encoding="utf-8") for path in paths}
        cls.guide = cls.documents[ROOT / "references/technologies.md"]
        cls.skill = cls.documents[ROOT / "SKILL.md"]
        cls.models = cls.documents[ROOT / "references/models.md"]

    def check_command(self, command):
        argv = shlex.split(command.replace("$phase", "locks").replace("$code", "INV-UNMARKED"))
        args = cli.parser().parse_args(argv)
        if args.command in {"plan", "check"}:
            if args.review_input == Path("$review_file"):
                # The docs use a placeholder. Supply an existing file for preflight.
                args.review_input = Path(__file__)
            checkout = SimpleNamespace(revision=lambda ref: ref, tree=lambda ref: ref,
                                       metadata=stop_at_metadata)
            with self.assertRaises(SelectionStarted):
                plan(checkout, args)
        elif args.command in {"scaffold", "explain"}:
            # Check dispatch and argument rules without loading a crate or writing stubs.
            output = StringIO()
            with (redirect_stdout(output), redirect_stderr(output),
                  patch.object(cli.contributor, "scaffold_function", return_value=[]),
                  patch.object(cli.contributor, "scaffold_crate", return_value=[])):
                result = cli.main(ROOT, argv)
            self.assertEqual(result, 0, output.getvalue())

    def test_documented_commands_parse(self):
        for path, document in self.documents.items():
            for invocation, bare in INLINE_COMMAND.findall(FENCES.sub("", document)):
                command = invocation or bare
                with self.subTest(file=path.name, command=command):
                    self.check_command(command)
            for label, script in EXAMPLES.findall(document):
                if label == "dependency-policy":
                    self.assertEqual(path.name, "technologies.md")
                    continue
                for line in script.splitlines():
                    if line.strip() and not line.lstrip().startswith("#"):
                        with self.subTest(file=path.name, example=label, command=line):
                            if label == "implement":
                                entry = ".agents/skills/implement/implement "
                                self.assertTrue(line.startswith(entry))
                                self.check_command("check " + line.removeprefix(entry))
                            else:
                                self.assertTrue(line.startswith(LAUNCHER + " "))
                                self.check_command(line.removeprefix(LAUNCHER + " "))

    def test_fixture_examples_have_ids(self):
        examples = example_commands(Checkout(ROOT))
        self.assertEqual(set(examples), {
            "setup", "charter", "plan", "scaffold-function", "scaffold-crate",
            "implement", "check", "check-write", "push", "acceptance", "explain", "dependency-policy",
        })

    def test_standalone_dependency_policy_command(self):
        development = section(self.guide, "Development checks")
        script = example_commands(Checkout(ROOT))["dependency-policy"]
        self.assertIn(("dependency-policy", script), EXAMPLES.findall(development))
        self.assertEqual(script.splitlines()[0], "cd api")
        self.assertEqual(shlex.split(script.replace("\\\n", " ")), [
            "cd", "api",
            "tools=$PWD/target/openchrono/tools",
            "PATH=$tools/bin:$PATH",
            "CARGO_HOME=$tools/cargo",
            "RUSTUP_HOME=$tools/rustup",
            f"RUSTUP_TOOLCHAIN={RUST['workspace']}",
            "$tools/bin/cargo-deny", "--locked", "--all-features", "check", "bans",
        ])

        with TemporaryDirectory(prefix="cma guide ") as directory:
            root = Path(directory).resolve()
            source = Checkout(root / "source" / ROOT.relative_to(ROOT.parents[2]))
            source.skill.mkdir(parents=True)
            (source.api / "formal").mkdir(parents=True)
            inputs = b'{"shared_paths":[],"test_programs":[],"image_packages":{}}\n'
            (source.api / "formal/product-inputs.json").write_bytes(b'{"image_packages":{"unrelated":["other"]}}')
            policy = b'[bans]\nwildcards = "deny"\n'
            (source.api / "deny.toml").write_bytes(policy)
            (source.root / ".github/cma-ci").mkdir(parents=True)
            services = ["input-side", "output-side"]
            with patch("self_test.subprocess.run"):
                fixture = create_fixture(source, root / "fixture", services)
            manifest = tomllib.loads((fixture.api / "Cargo.toml").read_text())
            self.assertEqual(manifest["workspace"]["metadata"]["cma"]["charter"]["services"], services)
            architecture = tomllib.loads((fixture.root / ".github/cma-ci/policy/architecture.toml").read_text())
            for name, side in zip(("north", "south"), services, strict=True):
                package = tomllib.loads((fixture.api / "crates" / name / "Cargo.toml").read_text())
                self.assertEqual(package["package"]["metadata"]["cma"]["side"], side)
                self.assertEqual([r["service"] for r in architecture["packages"] if r["name"] == name], [side])
            self.assertEqual((fixture.api / "deny.toml").read_bytes(), policy)
            self.assertEqual((fixture.api / "formal/product-inputs.json").read_bytes(), inputs)
            self.assertEqual(set(read_registry(fixture.root)), set())
            self.assertEqual(catalog(fixture, {}), ({}, []))

            deny = source.tools / "bin/cargo-deny"
            deny.parent.mkdir(parents=True)
            deny.write_text(
                '#!/bin/sh\nprintf "%s\\n" "$PWD" "$PATH" "$CARGO_HOME" "$RUSTUP_HOME" "$RUSTUP_TOOLCHAIN" "$@"\n',
                encoding="utf-8",
            )
            deny.chmod(0o755)
            path = "/bin:/usr/bin"
            result = subprocess.run(["/bin/sh", "-ec", script], cwd=fixture.root,
                                    env={"PATH": path}, capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.splitlines(), [
                str(fixture.api), f"{fixture.tools / 'bin'}:{path}",
                str(fixture.tools / "cargo"), str(fixture.tools / "rustup"), RUST["workspace"],
                "--locked", "--all-features", "check", "bans",
            ])

    def test_local_links_resolve(self):
        for path, document in self.documents.items():
            for link in re.findall(r"\[[^\]\n]+\]\(([^)\s]+)\)", FENCES.sub("", document)):
                url = urlsplit(link)
                if url.scheme or url.netloc:
                    continue
                target = path.parent / unquote(url.path) if url.path else path
                with self.subTest(file=path.name, link=link):
                    # Plugin hosts copy the skills without the workspace.
                    self.assertTrue(target.resolve().is_relative_to(ROOT.parent),
                                    f"Link outside the installed skills: {link}")
                    self.assertTrue(target.is_file(), f"Missing local link target {target}")
                    if url.fragment:
                        self.assertIn(unquote(url.fragment), headings(target.read_text(encoding="utf-8")))

    def test_installed_versions_match_setup(self):
        tools = section(self.guide, "Installed tools")
        rows = table_rows(tools)
        installed = {tool: (setup, use) for tool, setup, use in rows}
        labels = {
            "verus": "Verus", "z3": "Z3", "nextest": "cargo-nextest", "mutants": "cargo-mutants",
            "public-api": "cargo-public-api", "semver-checks": "cargo-semver-checks", "deny": "cargo-deny",
            "java": "Temurin JRE", "tlc-release": "TLA+ tools",
        }
        self.assertEqual(set(labels) | {"tlc"}, set(VERSION))
        self.assertEqual(set(installed), {
            f"Python {self.python_versions()[0]} or later",
            *(f"Rust {version}" for version in RUST.values()),
            *(f"{label} {VERSION[pin]}" for pin, label in labels.items()),
        })
        self.assertEqual(len(rows), len(installed), "Duplicate installed-tool row")
        for role, version in RUST.items():
            with self.subTest(toolchain=role):
                setup, _ = installed[f"Rust {version}"]
                for component in DATA["rust"][role]["components"]:
                    self.assertIn(component, setup.lower())
        self.assertEqual(version_mentions(tools, "TLC"), {VERSION["tlc"]})
        self.assertRegex(installed[f"Rust {RUST['nightly']}"][1], rf"\brustdoc JSON format {RUSTDOC_JSON}\b")
        deny_example = section(self.guide, "Development checks")
        self.assertEqual(re.findall(r"\bRUSTUP_TOOLCHAIN=(\S+)", deny_example), [RUST["workspace"]])
        hosts = {"Linux x86-64": {"x86-linux"}, "macOS arm64": {"arm64-macos"},
                 "both hosts": {"x86-linux", "arm64-macos"}}
        for pin in ("nextest", "mutants", "public-api", "semver-checks", "deny"):
            with self.subTest(tool=pin):
                setup, _ = installed[f"{labels[pin]} {VERSION[pin]}"]
                methods = {"source": set(), "release": set()}
                for method, host in re.findall(r"`(source|release)` on ([^,]+)", setup):
                    methods[method].update(hosts[host])
                self.assertEqual(methods, {
                    "source": {host for host in DATA["rust_builds"] if pin in DATA["rust_builds"][host]},
                    "release": {host for host in DATA["rust_builds"] if pin in DATA["artifacts"][host]},
                })

    def python_versions(self):
        launcher = (ROOT / "verify").read_text(encoding="utf-8")
        minimum = re.search(r"sys\.version_info < \((\d+, \d+, \d+)\)", launcher)
        bootstrap = re.search(r'asset="cpython-(\d+\.\d+\.\d+)%2B', launcher)
        self.assertIsNotNone(minimum, "Cannot find the launcher Python minimum")
        self.assertIsNotNone(bootstrap, "Cannot find the launcher bootstrap version")
        return minimum[1].replace(", ", "."), bootstrap[1]

    def test_python_launcher_requirements_are_documented(self):
        minimum_version, bootstrap = self.python_versions()
        for name, document in (("SKILL.md", self.skill), ("technologies.md", self.guide)):
            with self.subTest(file=name):
                self.assertEqual(set(re.findall(r"\bPython\s+(\d+\.\d+\.\d+)\b", document)), {minimum_version})
                self.assertEqual(set(re.findall(r"\bCPython\s+(\d+\.\d+\.\d+)\b", document)), {bootstrap})
                for tool in ("POSIX shell", "mktemp", "sha256sum", "shasum"):
                    self.assertIn(tool, document, tool)
        for document, heading in ((self.skill, "Prepare the checkout"), (self.guide, "Installed tools")):
            tools = set(re.findall(r"[\w-]+", section(document, heading).lower()))
            self.assertLessEqual({"curl", "git", "tar", "unzip", "cc", "rustup"}, tools)

    def test_versions_outside_the_installed_tools_table_match_pins(self):
        mutation = section(self.guide, "3. Exercise real execution and scheduling", level=3)
        for document, label, pin in (
            (mutation, "cargo-nextest", "nextest"),
            (self.models, "TLA+ tools", "tlc-release"),
            (self.models, "TLC", "tlc"),
        ):
            with self.subTest(tool=label):
                self.assertEqual(version_mentions(document, label), {VERSION[pin]})

    def test_illustrative_scheduler_versions_are_consistent(self):
        behavior = section(self.guide, "Verification by behavior")
        scheduler_versions = [library.split() for library, _, _ in table_rows(behavior)]
        self.assertTrue(scheduler_versions)
        for library, version in scheduler_versions:
            with self.subTest(library=library):
                self.assertEqual(version_mentions(self.guide, library), {version})

    def test_every_phase_has_a_tool_and_evidence_entry(self):
        mapping = section(self.skill, "Which tools apply")
        self.assertIn("Cargo metadata", mapping.split("\n|", 1)[0])
        rows = table_rows(mapping)
        self.assertEqual([phase for _, phase, _ in rows], [f"`{phase}`" for phase in PHASES])
        required_tools = {
            "boundaries": ("cargo tree", "Clippy", "cargo-deny"),
            "inventory": ("Verus", "--no-verify --log vir"),
            "boundary-tests": ("cargo-nextest",),
            "mutation": ("cargo-mutants", f"cargo-nextest {VERSION['nextest']}"),
            "agreement": ("cargo-nextest",),
            "exploration": ("cargo-nextest",),
            "locks": ("cargo-nextest",),
        }
        for task, phase, evidence in rows:
            with self.subTest(phase=phase):
                self.assertTrue(task and evidence)
                self.assertIn(phase, self.guide)
                for tool in required_tools.get(phase.strip("`"), ()):
                    self.assertIn(tool, evidence)
                if phase == "`product`":
                    self.assertNotIn("Cargo metadata", evidence)

    def test_verus_flags_match_the_runner(self):
        self.assertIn("`--no-verify --log vir`", self.guide)
        self.assertIn("--no-cheating", FLAGS)
        self.assertIn("`--no-cheating`", self.guide)
        rlimit = FLAGS[FLAGS.index("--rlimit") + 1]
        self.assertEqual(re.findall(r"`--rlimit (\d+)`", self.guide), [rlimit])

    def test_model_profile_limits_match_registry_validation(self):
        limits = table_rows(section(self.guide, "Existing protocol models"))
        self.assertEqual([row[0] for row in limits], ["Minimum", "Maximum"])
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for row, delta in zip(limits, (-1, 1)):
                profile = dict(zip(("workers", "heap_mib", "timeout_seconds"), map(int, row[1:])))
                self.assertEqual(len(profile), 3)
                self.model_example(root, profile)
                for field, value in profile.items():
                    with self.subTest(limit=row[0], field=field), self.assertRaises(ValueError):
                        self.model_example(root, dict(profile, **{field: value + delta}))

    def model_example(self, root, profile):
        folder = "api/tests/integration/models/counter"
        entry = dict(profile, owner="counter", anchor_match="function-line",
                     coverage=folder + "/coverage.json", cases=folder + "/cases.json",
                     entry=folder + "/model/Counter.tla")
        registry = root / "api/formal/models.json"
        registry.parent.mkdir(parents=True, exist_ok=True)
        registry.write_text(json.dumps({"version": 1, "models": {"counter": entry}}), encoding="utf-8")
        return read_registry(root)["counter"]

    def test_scheduler_example_loads_as_a_local_registration(self):
        example = json_example(section(self.guide, "Register a test that uses a scheduler"))
        with TemporaryDirectory() as directory:
            root = Path(directory)
            checkout = Checkout(root / ROOT.relative_to(ROOT.parents[2]))
            shared = checkout.api / "formal/checks.json"
            shared.parent.mkdir(parents=True)
            shared.write_text('{"schema": 1, "checks": [], "requirements": []}', encoding="utf-8")
            crate = checkout.api / "crates/counter"
            registration = crate / "formal/checks.json"
            registration.parent.mkdir(parents=True)
            registration.write_text(example, encoding="utf-8")
            cases, requirements = catalog(checkout, {"counter": {
                "manifest_path": str(crate / "Cargo.toml"),
                "targets": [{"name": "revisions", "kind": ["test"]}],
                "features": {"model-locks": []},
            }})
            self.assertTrue(cases and requirements)

    def test_exploration_agreement_guidance_is_conditional(self):
        exploration = self.documents[ROOT / "references/exploration.md"]
        introduction = exploration.split("\n## Register an applicable check\n", 1)[0]
        self.assertRegex(" ".join(introduction.split()),
                         r"For exploration that depends on store behavior, run one agreement suite")
        opening = introduction.split("\n\n", 2)[1]
        self.assertIn("Use a controlled test store when the result depends on store behavior.",
                      " ".join(opening.split()))

    def test_model_receipt_documents_acceptance_and_evidence(self):
        cases = section(self.models, "Cases and controls", level=3)
        self.assertIn("`evidence.cases`", cases)
        receipt = cases.split("`evidence.cases`", 1)[1].split("\n\n", 1)[0]
        receipt_fields = {field.name for field in fields(ModelReceipt)}
        documented = set(re.findall(r"`([a-z_]+)`", receipt)) & receipt_fields
        self.assertLessEqual({"case", "status", "rule", "control", "states", "ok"}, documented)
        self.assertRegex(receipt, r"`ok`\s+is\s+`true`")

    def test_model_examples_load_with_the_registered_schemas(self):
        read_coverage(json_example(section(self.models, "Source coverage", level=3)),
                      mode="function-line")
        example = json_example(section(self.models, "Cases and controls", level=3))
        with TemporaryDirectory() as directory:
            root = Path(directory)
            registration = self.model_example(root, {"workers": 1, "heap_mib": 512, "timeout_seconds": 60})
            entry = root / registration.entry
            entry.parent.mkdir(parents=True)
            entry.touch()  # The loader requires an entry file to validate the case data.
            (root / registration.cases).write_text(example, encoding="utf-8")
            cases = load_cases(root, registration)
            self.assertTrue(any(case.expected and case.control for case in cases.values()))
