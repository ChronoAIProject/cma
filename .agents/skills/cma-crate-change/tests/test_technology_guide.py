"""Keep the contributor's tool and phase tables in sync with the local command."""

from pathlib import Path
import re
import shlex
import unittest

from cli import parser
from pipeline import PHASES
from tool_pins import RUST, RUSTDOC_JSON, VERSION


ROOT = Path(__file__).resolve().parents[1]


class TechnologyGuide(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.guide = (ROOT / "references/technologies.md").read_text(encoding="utf-8")
        cls.skill = (ROOT / "SKILL.md").read_text(encoding="utf-8")

    def test_documented_commands_parse(self):
        commands = re.findall(r'`"\$tool" ([^`]+)`', self.guide)
        self.assertTrue(commands)
        for command in commands:
            with self.subTest(command=command):
                parser().parse_args(shlex.split(command.replace("$phase", "locks")))

    def test_installed_versions_match_setup(self):
        section = self.guide.split("## Installed tools\n")[1].split("\n## ")[0]
        for tool, version in (VERSION | RUST).items():
            with self.subTest(tool=tool):
                self.assertRegex(section, rf"(?<![.\d]){re.escape(version)}(?![.\d])")
        self.assertIn(f"rustdoc JSON format {RUSTDOC_JSON}", section)

    def test_every_phase_has_a_tool_and_evidence_entry(self):
        mapping = self.skill.split("## Which tools apply\n")[1].split("\n## ")[0]
        rows = [line.split("|") for line in mapping.splitlines() if line.startswith("| ")]
        phases = set()
        for row in rows[1:]:
            _, task, phase, evidence, _ = row
            self.assertTrue(task.strip() and evidence.strip())
            names = re.findall(r"`([a-z-]+)`", phase)
            self.assertTrue(names, task)
            phases.update(names)
        self.assertEqual(phases, set(PHASES))
