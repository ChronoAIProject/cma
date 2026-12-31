"""Exercise the package evidence binding check on synthetic Git commits."""

from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

CHECKER = Path(__file__).with_name("package-evidence-binding.py").resolve()
RECIPE = Path("api/crates/layer4-runtime/Dockerfile")
CATALOGS = ("image-package-evidence.json", "image-omarchy-package-evidence.json")


class PackageEvidenceBindingTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.repo = Path(temporary.name)
        self.git("init", "-q")
        (self.repo / RECIPE).parent.mkdir(parents=True)
        (self.repo / RECIPE).write_bytes(b"FROM scratch\n")
        (self.repo / ".github/scripts").mkdir(parents=True)
        for name in CATALOGS:
            self.write_catalog(name, b"FROM scratch\n")
        self.initial = self.commit("Initial package recipe")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True).strip()

    def commit(self, message):
        self.git("add", "--", ".github/scripts", str(RECIPE))
        self.git("-c", "user.name=Test Author", "-c", "user.email=test@example.invalid",
                 "-c", "commit.gpgsign=false", "commit", "-qm", message)
        return self.git("rev-parse", "HEAD")

    def write_catalog(self, name, source):
        digest = sha256(source).hexdigest()
        catalog = {"entries": [{"ownership": {"build_inputs": {str(RECIPE): digest}}}]}
        (self.repo / ".github/scripts" / name).write_text(json.dumps(catalog), encoding="utf-8")

    def check(self, catalog, *sources):
        return subprocess.run([sys.executable, "-B", str(CHECKER), catalog, *sources],
                              cwd=self.repo, capture_output=True, text=True, check=False)

    def test_both_catalogs_match_committed_sources(self):
        (self.repo / RECIPE).write_bytes(b"Uncommitted change\n")
        result = self.check(self.initial, self.initial)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.count("1/1 build-input bindings match"), 2)

    def test_changed_source_refuses_even_when_only_one_catalog_is_stale(self):
        source = b"FROM scratch\nLABEL recipe=updated\n"
        (self.repo / RECIPE).write_bytes(source)
        self.write_catalog(CATALOGS[0], source)
        changed = self.commit("Update recipe and first evidence catalog")
        result = self.check(changed, changed)
        self.assertEqual(result.returncode, 1)
        self.assertIn(CATALOGS[0] + ": 1/1", result.stdout)
        self.assertIn(CATALOGS[1] + ": 0/1", result.stdout)
        self.assertIn(str(RECIPE), result.stderr)

    def test_symlink_is_not_a_regular_build_input(self):
        (self.repo / RECIPE).unlink()
        (self.repo / RECIPE).symlink_to("FROM scratch\n")
        changed = self.commit("Replace recipe with symlink")
        result = self.check(self.initial, changed)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count("0/1 build-input bindings match"), 2)


if __name__ == "__main__":
    unittest.main()
