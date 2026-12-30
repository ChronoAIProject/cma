"""Keep both skill entry points bound to a single verification command."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

PLUGIN = Path(__file__).resolve().parents[3]


class PluginTests(unittest.TestCase):
    def test_hosts_load_the_same_skills(self):
        portable = json.loads((PLUGIN / "plugin.json").read_text())
        claude = json.loads((PLUGIN / ".claude-plugin/plugin.json").read_text())
        marketplace = json.loads((PLUGIN / "plugins/marketplace.json").read_text())
        self.assertEqual(portable["name"], "openchrono")
        self.assertEqual(claude, {k: v for k, v in portable.items() if k != "$schema"})
        entry, = marketplace["plugins"]
        self.assertEqual(entry["name"], portable["name"])
        self.assertEqual(entry["source"], {"source": "local", "path": "./.agents"})
        for name in ("implement", "verify"):
            directory = PLUGIN / "skills" / name
            heading = (directory / "SKILL.md").read_text().split("---", 2)[1]
            self.assertIn(f"name: {name}", heading.splitlines())
            self.assertTrue(os.access(directory / name, os.X_OK))

    def test_implement_forwards_arguments_results_and_exit_status(self):
        with TemporaryDirectory(prefix="local checkout ") as directory:
            root = Path(directory)
            for name in ("implement", "verify"):
                (root / name).mkdir()
            finish = root / "implement/implement"
            shutil.copy2(PLUGIN / "skills/implement/implement", finish)
            check = root / "verify/verify"
            check.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\necho receipt >&2\nexit "$RESULT"\n')
            check.chmod(0o755)
            for status in (0, 1, 3):
                with self.subTest(status=status):
                    args = ["--base", "HEAD~2", "--crate", "sample", "--json",
                            "--review-input", "a path with spaces"]
                    run = subprocess.run([finish, *args], cwd=root, text=True, capture_output=True,
                                         env=dict(os.environ, RESULT=str(status)), timeout=10)
                    self.assertEqual(run.returncode, status)
                    self.assertEqual(run.stdout.splitlines(), ["check", *args])
                    self.assertEqual(run.stderr, "receipt\n")

    def formal_checkouts(self):
        directory = TemporaryDirectory(prefix="formal script ")
        self.addCleanup(directory.cleanup)
        root = Path(directory.name).resolve()
        source, other = root / "source", root / "other"
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(CMA_PYTHON=sys.executable, GIT_CEILING_DIRECTORIES=str(root.parent))
        for checkout in (source, other):
            subprocess.run(["git", "init", "-q", checkout], check=True, env=env, timeout=10)
            (checkout / "api").mkdir()
            (checkout / "api/Cargo.toml").touch()
            skill = checkout / ".agents/skills/verify"
            (skill / "lib").mkdir(parents=True)
            shutil.copy2(PLUGIN / "skills/verify/verify", skill / "verify")
            (skill / "lib/entry.py").write_text(
                "import json, sys\n"
                "from pathlib import Path\n"
                "print(json.dumps([__file__, str(Path.cwd()), sys.argv[1:]]))\n"
                "sys.exit(3)\n"
            )
        script = source / "api/formal/run.sh"
        script.parent.mkdir()
        shutil.copy2(PLUGIN.parent / "api/formal/run.sh", script)
        args = ["--quick", "--logic", "input file.tsv", "--json"]
        return root, source, other, script, args, env

    def test_formal_script_ignores_callers_git_checkout(self):
        _, source, other, script, args, env = self.formal_checkouts()
        env.update(GIT_DIR=str(other / ".git"), GIT_WORK_TREE=str(other))
        result = subprocess.run([script, *args], cwd=other, env=env,
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 3, result.stderr)
        self.assertEqual(json.loads(result.stdout), [
            str(source / ".agents/skills/verify/lib/entry.py"), str(other), ["compat", *args],
        ])

    def test_formal_script_cannot_borrow_callers_git_directory(self):
        root, source, other, script, args, env = self.formal_checkouts()
        (source / ".git").rename(root / "detached")
        env.update(GIT_DIR=str(other / ".git"))
        result = subprocess.run([script, *args], cwd=other, env=env,
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(json.loads(result.stdout)["refusals"][0]["code"], "INPUT-MISSING")

    def test_formal_script_uses_its_own_checkout_and_preserves_caller_paths(self):
        root, source, other, script, args, env = self.formal_checkouts()
        for caller in (root, source / "api", other / "api"):
            with self.subTest(caller=caller):
                result = subprocess.run([script, *args], cwd=caller, env=env,
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 3, result.stderr)
                self.assertEqual(json.loads(result.stdout), [
                    str(source / ".agents/skills/verify/lib/entry.py"), str(caller), ["compat", *args],
                ])

        # Direct calls, including compat from a cached plugin, follow the caller.
        cache = root / "cache/skills/verify"
        cache.mkdir(parents=True)
        shutil.copy2(PLUGIN / "skills/verify/verify", cache / "verify")
        direct = ["compat", *args]
        for launcher in (source / ".agents/skills/verify/verify", cache / "verify"):
            with self.subTest(launcher=launcher):
                result = subprocess.run([launcher, *direct], cwd=other, env=env,
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 3, result.stderr)
                self.assertEqual(json.loads(result.stdout), [
                    str(other / ".agents/skills/verify/lib/entry.py"), str(other), direct,
                ])
            with self.subTest(launcher=launcher, outside=True):
                result = subprocess.run([launcher, *direct], cwd=root, env=env,
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertEqual(json.loads(result.stdout)["refusals"][0]["code"], "INPUT-MISSING")

    def test_installed_entry_points_use_the_checkout_even_below_the_root(self):
        with TemporaryDirectory(prefix="workspace with spaces ") as directory:
            root = Path(directory).resolve()
            # Use two independent Git roots so the missing-workspace case is
            # deterministic even when the host puts temporary files in a repo.
            repo, other = root / "checkout", root / "other"
            env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            for path in (repo, other):
                subprocess.run(["git", "init", "-q", path], check=True, env=env, timeout=10)
            api = repo / "api"
            api.mkdir()
            (api / "Cargo.toml").touch()
            target = repo / ".agents/skills/verify/verify"
            target.parent.mkdir(parents=True)
            target.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\necho checkout >&2\nexit 3\n')
            target.chmod(0o755)
            installed = root / "plugin cache/skills"
            for name in ("implement", "verify"):
                (installed / name).mkdir(parents=True)
                shutil.copy2(PLUGIN / "skills" / name / name, installed / name / name)
            args = ["check", "--base", "HEAD", "--review-input", "input path", "--json"]
            for name in ("implement", "verify"):
                command = [installed / name / name, *(args[1:] if name == "implement" else args)]
                for cwd in (repo, api):
                    with self.subTest(name=name, cwd=cwd):
                        result = subprocess.run(command, cwd=cwd, capture_output=True, text=True, env=env, timeout=10)
                        self.assertEqual(result.returncode, 3, result.stderr)
                        self.assertEqual(result.stdout.splitlines(), args)
                        self.assertEqual(result.stderr, "checkout\n")
                run = subprocess.run(command, cwd=other, capture_output=True, text=True, env=env, timeout=10)
                self.assertEqual(run.returncode, 1)
                self.assertEqual(json.loads(run.stdout)["refusals"][0]["code"], "INPUT-MISSING")
            setup = subprocess.run([installed / "verify/verify", "setup"], cwd=other,
                                   capture_output=True, text=True, env=env, timeout=10)
            self.assertEqual(setup.returncode, 1)
            self.assertIn("[INPUT-MISSING]", setup.stderr)
            self.assertFalse((root / "api").exists())

    def test_plugin_loaded_from_another_checkout_uses_the_current_workspace(self):
        with TemporaryDirectory(prefix="plugin source ") as directory:
            root = Path(directory).resolve()
            source, current = root / "source", root / "current"
            env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            for path in (source, current):
                subprocess.run(["git", "init", "-q", path], check=True, env=env, timeout=10)
                (path / "api").mkdir()
                (path / "api/Cargo.toml").touch()
            # A client can load the plugin by path and then switch worktrees.
            for name in ("implement", "verify"):
                entry = source / ".agents/skills" / name / name
                entry.parent.mkdir(parents=True)
                shutil.copy2(PLUGIN / "skills" / name / name, entry)
            # Fail before Python starts if the source launcher takes the wrong branch.
            env["CMA_PYTHON"] = ""
            target = current / ".agents/skills/verify/verify"
            target.parent.mkdir(parents=True)
            target.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\nexit 3\n')
            target.chmod(0o755)
            args = ["check", "--base", "HEAD", "--json"]
            for present in (True, False):
                if not present:
                    target.rename(target.with_suffix(".saved"))
                for name in ("implement", "verify"):
                    launcher = source / ".agents/skills" / name / name
                    command = [launcher, *(args[1:] if name == "implement" else args)]
                    with self.subTest(name=name, present=present):
                        result = subprocess.run(command, cwd=current / "api", text=True,
                                                capture_output=True, env=env, timeout=10)
                        if present:
                            self.assertEqual(result.returncode, 3, result.stderr)
                            self.assertEqual(result.stdout.splitlines(), args)
                        else:
                            self.assertEqual(result.returncode, 1)
                            self.assertTrue(result.stdout, result.stderr)
                            self.assertEqual(json.loads(result.stdout)["refusals"][0]["code"], "INPUT-MISSING")

    def test_source_plugin_refuses_to_use_its_own_checkout_when_the_caller_has_none(self):
        with TemporaryDirectory(prefix="outside workspace ") as directory:
            caller = Path(directory).resolve()
            env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            # The test runner may place temporary directories inside the repository.
            env["GIT_CEILING_DIRECTORIES"] = str(caller.parent)
            env["CMA_PYTHON"] = ""  # The launcher must refuse before choosing Python.
            for name, args in (("implement", ["--base", "HEAD", "--json"]),
                               ("verify", ["check", "--base", "HEAD", "--json"]),
                               ("verify", ["setup"])):
                with self.subTest(name=name, args=args):
                    launcher = PLUGIN / "skills" / name / name
                    result = subprocess.run([launcher, *args], cwd=caller, env=env,
                                            capture_output=True, text=True, timeout=10)
                    self.assertEqual(result.returncode, 1)
                    if "--json" in args:
                        self.assertTrue(result.stdout, result.stderr)
                        self.assertEqual(json.loads(result.stdout)["refusals"][0]["code"], "INPUT-MISSING")
                    else:
                        self.assertIn("[INPUT-MISSING]", result.stderr)
            self.assertEqual(list(caller.iterdir()), [])
