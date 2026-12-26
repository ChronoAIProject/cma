"""Check the links, commands, pins and phases in the contributor guide."""

from pathlib import Path
import re
import shlex
from types import SimpleNamespace
import unittest
from urllib.parse import unquote, urlsplit

from cli import parser
from pipeline import PHASES, plan
from self_test import EXAMPLES
from tool_pins import DATA, RUST, RUSTDOC_JSON, VERSION


ROOT = Path(__file__).resolve().parents[1]
LAUNCHER = ".agents/skills/cma-crate-change/cma-crate-change"
FENCES = re.compile(r"^```[^\n]*\n.*?^```[ \t]*$", re.MULTILINE | re.DOTALL)
INLINE_COMMAND = re.compile(
    rf'`(?:"\$tool"|{re.escape(LAUNCHER)}|cma-crate-change) ([^`\n]+)`'
    r"|`([a-z][\w-]* --[a-z][^`\n]*)`"
)


def section(markdown, heading):
    return markdown.split(f"\n## {heading}\n", 1)[1].split("\n## ", 1)[0]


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
        paths = [ROOT / "SKILL.md", *sorted((ROOT / "references").glob("*.md"))]
        cls.documents = {path: path.read_text(encoding="utf-8") for path in paths}
        cls.guide = cls.documents[ROOT / "references/technologies.md"]
        cls.skill = cls.documents[ROOT / "SKILL.md"]

    def check_command(self, command):
        args = parser().parse_args(shlex.split(command.replace("$phase", "locks")))
        if args.command in {"plan", "check"}:
            if args.review_input == Path("$review_file"):
                # The docs use a placeholder. Supply an existing file for preflight.
                args.review_input = Path(__file__)
            checkout = SimpleNamespace(revision=lambda ref: ref, metadata=stop_at_metadata)
            with self.assertRaises(SelectionStarted):
                plan(checkout, args)

    def test_documented_commands_parse(self):
        for path, document in self.documents.items():
            for invocation, bare in INLINE_COMMAND.findall(FENCES.sub("", document)):
                command = invocation or bare
                with self.subTest(file=path.name, command=command):
                    self.check_command(command)
            for label, script in EXAMPLES.findall(document):
                for line in script.splitlines():
                    if line.strip() and not line.lstrip().startswith("#"):
                        with self.subTest(file=path.name, example=label, command=line):
                            self.assertTrue(line.startswith(LAUNCHER + " "))
                            self.check_command(line.removeprefix(LAUNCHER + " "))

    def test_local_links_resolve(self):
        for path, document in self.documents.items():
            for link in re.findall(r"\[[^\]\n]+\]\(([^)\s]+)\)", FENCES.sub("", document)):
                url = urlsplit(link)
                if url.scheme or url.netloc:
                    continue
                target = path.parent / unquote(url.path) if url.path else path
                with self.subTest(file=path.name, link=link):
                    self.assertTrue(target.is_file(), f"Missing local link target {target}")
                    if url.fragment:
                        self.assertIn(unquote(url.fragment), headings(target.read_text(encoding="utf-8")))

    def test_installed_versions_match_setup(self):
        tools = section(self.guide, "Installed tools")
        installed = {tool: (setup, use) for tool, setup, use in table_rows(tools)}
        labels = {
            "verus": "Verus", "z3": "Z3", "nextest": "cargo-nextest", "mutants": "cargo-mutants",
            "public-api": "cargo-public-api", "semver-checks": "cargo-semver-checks", "deny": "cargo-deny",
            "java": "Temurin JRE", "tlc-release": "TLA+ tools",
        }
        self.assertEqual(set(labels) | {"tlc"}, set(VERSION))
        for pin, label in labels.items():
            with self.subTest(tool=label):
                self.assertIn(f"{label} {VERSION[pin]}", installed)
        for role, version in RUST.items():
            with self.subTest(toolchain=role):
                setup, _ = installed[f"Rust {version}"]
                for component in DATA["rust"][role]["components"]:
                    self.assertIn(component, setup.lower())
        tlc = re.escape(VERSION["tlc"])
        self.assertRegex(installed[f"TLA+ tools {VERSION['tlc-release']}"][1], rf"\bTLC {tlc}(?![.\d])")
        self.assertRegex(installed[f"Rust {RUST['nightly']}"][1], rf"\brustdoc JSON format {RUSTDOC_JSON}\b")

    def test_python_launcher_requirements_are_documented(self):
        launcher = (ROOT / "cma-crate-change").read_text(encoding="utf-8")
        minimum = re.search(r"sys\.version_info < \((\d+, \d+, \d+)\)", launcher)
        bootstrap = re.search(r'asset="cpython-(\d+\.\d+\.\d+)%2B', launcher)
        self.assertIsNotNone(minimum, "Cannot find the launcher Python minimum")
        self.assertIsNotNone(bootstrap, "Cannot find the launcher bootstrap version")
        minimum_version = minimum[1].replace(", ", ".")
        for name, document in (("SKILL.md", self.skill), ("technologies.md", self.guide)):
            with self.subTest(file=name):
                self.assertEqual(set(re.findall(r"\bPython\s+(\d+\.\d+\.\d+)\b", document)), {minimum_version})
                self.assertEqual(set(re.findall(r"\bCPython\s+(\d+\.\d+\.\d+)\b", document)), {bootstrap[1]})
                for tool in ("POSIX shell", "mktemp", "sha256sum", "shasum"):
                    self.assertIn(tool, document)

    def test_every_phase_has_a_tool_and_evidence_entry(self):
        mapping = section(self.skill, "Which tools apply")
        self.assertIn("Cargo metadata", mapping.split("\n|", 1)[0])
        rows = table_rows(mapping)
        self.assertCountEqual([phase for _, phase, _ in rows], [f"`{phase}`" for phase in PHASES])
        required_tools = {
            "boundaries": ("cargo tree", "Clippy"),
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
