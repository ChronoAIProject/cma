"""Exercise coverage writes with local packages and real filesystem changes."""

from contextlib import redirect_stderr, redirect_stdout
import csv
import errno
from io import StringIO
import os
from pathlib import Path
import stat
from tempfile import NamedTemporaryFile, TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from audit import CLAIM
from catalog import compare_logic, coverage
from generate import compare, render, replace, replace_many
import pipeline
from proof_pipeline import Session
from refusals import Refusal


class CoverageRenderTests(unittest.TestCase):
    header = (b"function\tfile\tdecision\tstatus\treason\tpredicate\tclient\tcontrol\t"
              b"category\tcrates\tboundary\tkind\n")

    def test_render_quotes_only_empty_final_fields(self):
        row = dict(function="grove::total", file="lib.rs", decision='Keep "total"\tfirst\t\nthen compare.',
                   status="proved", reason="Résumé", predicate="total_rule", client="caller",
                   control="total_rule", category="proof", crates="grove", boundary="")
        prefix = (b'grove::total\tlib.rs\t"Keep ""total""\tfirst\t\nthen compare."\tproved\t'
                  b'R\xc3\xa9sum\xc3\xa9\ttotal_rule\tcaller\ttotal_rule\tproof\tgrove\t\t')
        cases = [({"kind": "deciding"}, b"deciding\n", "deciding"),
                 ({"kind": ""}, b'""\n', ""),
                 ({}, b'""\n', ""),
                 ({"kind": None}, b'""\n', ""),
                 ({"kind": '"'}, b'""""\n', '"')]

        text = render(dict(row, **extra) for extra, _, _ in cases)
        self.assertEqual(text.encode(), self.header + b"".join(prefix + suffix for _, suffix, _ in cases))
        self.assertEqual(list(csv.DictReader(StringIO(text), delimiter="\t")),
                         [dict(row, kind=value) for _, _, value in cases])
        self.assertEqual(render([]).encode(), self.header)

    def test_legacy_logic_is_readable_and_proof_comparison_uses_canonical_bytes(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        crate = root / "grove"
        saved = crate / "formal/coverage.tsv"
        saved.parent.mkdir(parents=True)
        logic = root / "logic.tsv"
        rows = [dict(function="grove::label", file="lib.rs", decision="Source marker missing", status="unmarked",
                     reason="Inherited without a source marker", predicate="", client="", control="",
                     category="unmarked", crates="grove", boundary="", kind="")]
        prefix = (b"grove::label\tlib.rs\tSource marker missing\tunmarked\tInherited without a source marker"
                  b"\t\t\t\tunmarked\tgrove\t\t")
        legacy = self.header + prefix + b"\n"
        saved.write_bytes(legacy)
        logic.write_bytes(legacy)
        context = dict(root=root, package_name="grove")

        self.assertEqual(coverage(crate, package_name="grove", current_format=True), rows)
        compare_logic(logic, rows)
        compare(crate, rows, static=True, **context)
        with redirect_stdout(StringIO()), self.assertRaises(Refusal) as failure:
            compare(crate, rows, **context)
        self.assertEqual(failure.exception.code, "TABLE-STALE")
        self.assertEqual(saved.read_bytes(), legacy)

        with redirect_stdout(StringIO()):
            replace(crate, rows)
        self.assertEqual(saved.read_bytes(), self.header + prefix + b'""\n')
        self.assertEqual(coverage(crate, package_name="grove", current_format=True), rows)
        compare_logic(logic, rows)
        compare(crate, rows, static=True, **context)
        compare(crate, rows, **context)


class CoverageWriteTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.first = root / "grove"
        self.second = root / "marsh"
        self.first_table = self.first / "formal/coverage.tsv"
        self.second_table = self.second / "formal/coverage.tsv"
        self.first_table.parent.mkdir(parents=True)
        self.first_table.write_bytes(b"original grove table\n")
        self.first_table.chmod(0o640)
        self.second.mkdir()
        self.session = Session(None, {}, None, "comparison", write=True)
        self.addCleanup(self.session.close)
        self.session.prepared = {
            "grove": SimpleNamespace(directory=self.first, rows=[{"function": "grove::total", "status": "proved"}]),
            "marsh": SimpleNamespace(directory=self.second, rows=[{"function": "marsh::total", "status": "proved"}]),
        }
        self.out = self.enterContext(redirect_stdout(StringIO()))

    def assert_first_unchanged(self):
        self.assertEqual(self.first_table.read_bytes(), b"original grove table\n")
        self.assertEqual(stat.S_IMODE(self.first_table.stat().st_mode), 0o640)
        self.assertEqual(list(self.first_table.parent.iterdir()), [self.first_table])
        self.assertEqual(self.out.getvalue(), "")

    def test_success_replaces_and_creates_tables(self):
        self.session.write()
        for table, function in ((self.first_table, "grove::total"), (self.second_table, "marsh::total")):
            self.assertIn(function + "\t", table.read_text())
            self.assertEqual(stat.S_IMODE(table.stat().st_mode), 0o644)
            self.assertEqual(list(table.parent.iterdir()), [table])
        self.assertEqual(self.out.getvalue(), f"Wrote {self.first_table}\nWrote {self.second_table}\n")

    def test_package_local_formal_alias_is_written(self):
        directory = self.first / "table-store"
        self.first_table.parent.rename(directory)
        self.first_table.parent.symlink_to(directory.name, target_is_directory=True)

        self.session.write()

        self.assertEqual(self.first_table.parent.readlink(), Path(directory.name))
        actual_table = directory / self.first_table.name
        self.assertIn(b"grove::total", actual_table.read_bytes())
        self.assertEqual(list(directory.iterdir()), [actual_table])
        self.assertEqual(self.out.getvalue(), f"Wrote {self.first_table}\nWrote {self.second_table}\n")

    def test_formal_alias_change_during_publication_restores_tables(self):
        replace_file = os.replace
        for retarget_first in (True, False):
            with self.subTest(retarget_first=retarget_first), TemporaryDirectory() as temporary, \
                    redirect_stdout(output := StringIO()):
                root = Path(temporary).resolve()
                first, second = root / "grove", root / "marsh"
                tables = []
                for crate in (first, second):
                    store = crate / "table-store"
                    store.mkdir(parents=True)
                    (crate / "formal").symlink_to(store.name, target_is_directory=True)
                    table = store / "coverage.tsv"
                    table.write_text(f"original {crate.name} table\n")
                    table.chmod(0o640)
                    tables.append(table)

                owner = first if retarget_first else second
                alternate = owner / "alternate-store"
                alternate.mkdir()
                independent = alternate / "coverage.tsv"
                independent.write_bytes(b"independent table\n")
                formal = owner / "formal"
                next_alias = owner / "next-alias"
                next_alias.symlink_to(alternate.name, target_is_directory=True)

                def state(path):
                    info = path.stat()
                    return path.read_bytes(), info.st_ino, info.st_mode

                before = {path: state(path) for path in (*tables, independent)}
                published = []

                def change_alias(source, destination):
                    replace_file(source, destination)
                    if not source.name.endswith(".original"):
                        published.append(destination)
                        if destination == tables[0]:
                            replace_file(next_alias, formal)

                roots = [(crate, [{"function": crate.name, "status": "proved"}])
                         for crate in (first, second)]
                with patch("generate.os.replace", side_effect=change_alias), self.assertRaises(Refusal) as caught:
                    replace_many(roots)

                self.assertEqual(caught.exception.code, "TABLE-LOCATION")
                self.assertEqual(formal.readlink(), Path(alternate.name))
                self.assertEqual(published, tables if retarget_first else tables[:1])
                self.assertEqual({path: state(path) for path in before}, before)
                self.assertEqual(list(root.rglob(".coverage-*")), [])
                self.assertEqual(output.getvalue(), "")

    def test_single_table_api_accepts_package_local_formal_alias(self):
        directory = self.second / "table-store"
        directory.mkdir()
        self.second_table.parent.symlink_to(directory.name, target_is_directory=True)

        replace(self.second, [{"function": "marsh::total", "status": "proved"}])

        self.assertEqual(self.second_table.parent.readlink(), Path(directory.name))
        self.assertIn(b"marsh::total", (directory / self.second_table.name).read_bytes())
        self.assertEqual(self.out.getvalue(), f"Wrote {self.second_table}\n")

    def test_formal_alias_cannot_point_to_another_package(self):
        external = self.first / "other-tables"
        external.mkdir()
        self.second_table.parent.symlink_to(external, target_is_directory=True)

        with self.assertRaises(Refusal) as failure:
            self.session.write()

        self.assertEqual(failure.exception.code, "TABLE-LOCATION")
        self.assertEqual(list(external.iterdir()), [])
        self.assert_first_unchanged()

    def test_distinct_paths_cannot_resolve_to_the_same_table(self):
        nested = self.first / "nested"
        nested.mkdir()
        shared = nested / "tables"
        self.first_table.parent.rename(shared)
        self.first_table.parent.symlink_to(shared, target_is_directory=True)
        (nested / "formal").symlink_to(shared, target_is_directory=True)
        self.session.prepared["marsh"].directory = nested

        with self.assertRaises(Refusal) as failure:
            self.session.write()

        self.assertEqual(failure.exception.code, "TABLE-LOCATION")
        self.assertIn("Duplicate coverage destination", str(failure.exception))
        self.assert_first_unchanged()

    def test_blocked_second_directory_changes_no_table(self):
        self.second_table.parent.write_bytes(b"user file blocking formal\n")
        with self.assertRaises(FileExistsError) as failure:
            self.session.write()
        self.assertEqual(Path(failure.exception.filename), self.second_table.parent)
        self.assertEqual(self.second_table.parent.read_bytes(), b"user file blocking formal\n")
        self.assert_first_unchanged()

    def test_second_destination_must_be_a_regular_file(self):
        self.second_table.parent.mkdir()
        user_file = self.second / "notes.txt"
        user_file.write_bytes(b"keep these notes\n")
        self.second_table.symlink_to(user_file)
        with self.assertRaises(OSError) as failure:
            self.session.write()
        self.assertEqual(Path(failure.exception.filename), self.second_table)
        self.assertEqual(self.second_table.readlink(), user_file)
        self.assertEqual(user_file.read_bytes(), b"keep these notes\n")
        self.assertEqual(list(self.second_table.parent.iterdir()), [self.second_table])
        self.assert_first_unchanged()

    def test_second_destination_cannot_be_a_fifo(self):
        self.second_table.parent.mkdir()
        os.mkfifo(self.second_table)

        with self.assertRaises(OSError) as failure:
            self.session.write()

        self.assertEqual(failure.exception.errno, errno.EINVAL)
        self.assertTrue(stat.S_ISFIFO(self.second_table.lstat().st_mode))
        self.assert_first_unchanged()

    def test_staged_write_failure_leaves_all_tables_unchanged(self):
        failure = OSError(errno.ENOSPC, "injected staging write failure")

        def refuse_write(_text):
            raise failure

        def temporary_file(*args, **kwargs):
            temporary = NamedTemporaryFile(*args, **kwargs)
            if kwargs["dir"] == self.second_table.parent:
                temporary.write = refuse_write
            return temporary

        with (patch("generate.tempfile.NamedTemporaryFile", side_effect=temporary_file),
              self.assertRaises(OSError) as caught):
            self.session.write()

        self.assertIs(caught.exception, failure)
        self.assertFalse(self.second_table.parent.exists())
        self.assert_first_unchanged()

    def test_second_replacement_failure_restores_first_and_preserves_error(self):
        self.second_table.parent.mkdir()
        self.second_table.write_bytes(b"original marsh table\n")
        self.second_table.chmod(0o600)
        real_replace = os.replace
        failure = OSError(errno.EACCES, "injected replacement failure", self.second_table)

        def fail_second(source, destination):
            self.assertEqual(Path(source).parent, destination.parent)
            if destination == self.second_table:
                self.assertIn(b"grove::total", self.first_table.read_bytes())
                self.assertEqual(self.out.getvalue(), "")
                raise failure
            real_replace(source, destination)

        with patch("generate.os.replace", side_effect=fail_second), self.assertRaises(OSError) as caught:
            self.session.write()
        self.assertIs(caught.exception, failure)
        self.assertEqual(self.second_table.read_bytes(), b"original marsh table\n")
        self.assertEqual(stat.S_IMODE(self.second_table.stat().st_mode), 0o600)
        self.assertEqual(list(self.second_table.parent.iterdir()), [self.second_table])
        self.assert_first_unchanged()

    def test_edit_to_later_destination_aborts_and_rolls_back_the_batch(self):
        self.second_table.parent.mkdir()
        self.second_table.write_bytes(b"old table\n")
        inode = self.second_table.stat().st_ino
        edit = b"editor saved new table bytes\n"
        replace_file = os.replace

        def edit_later_destination(source, destination):
            replace_file(source, destination)
            if destination == self.first_table and not source.name.endswith(".original"):
                self.second_table.write_bytes(edit)

        with patch("generate.os.replace", side_effect=edit_later_destination), self.assertRaises(OSError) as caught:
            self.session.write()
        self.assertEqual(caught.exception.errno, errno.EBUSY)
        self.assertEqual((self.second_table.read_bytes(), self.second_table.stat().st_ino), (edit, inode))
        self.assertEqual(list(self.second_table.parent.iterdir()), [self.second_table])
        self.assert_first_unchanged()

    def test_interrupt_after_backup_link_cleans_up_and_keeps_original(self):
        link = os.link
        failure = KeyboardInterrupt()
        inode = self.first_table.stat().st_ino

        def interrupt_after_link(source, destination):
            link(source, destination)
            raise failure

        with patch("generate.os.link", side_effect=interrupt_after_link), self.assertRaises(KeyboardInterrupt) as caught:
            self.session.write()
        self.assertIs(caught.exception, failure)
        self.assertEqual(self.first_table.stat().st_ino, inode)
        self.assertFalse(self.second_table.parent.exists())
        self.assert_first_unchanged()

    def test_replacement_failure_removes_a_new_first_table(self):
        self.first_table.unlink()
        self.first_table.parent.rmdir()
        real_replace = os.replace

        def fail_second(source, destination):
            if destination == self.second_table:
                self.assertTrue(self.first_table.is_file())
                raise OSError(errno.EACCES, "injected replacement failure", destination)
            real_replace(source, destination)

        with patch("generate.os.replace", side_effect=fail_second), self.assertRaises(OSError):
            self.session.write()
        self.assertFalse(self.first_table.parent.exists())
        self.assertFalse(self.second_table.parent.exists())
        self.assertEqual(self.out.getvalue(), "")

    def test_failed_restoration_keeps_original_for_recovery(self):
        real_replace = os.replace
        commit_error = OSError(errno.EACCES, "injected replacement failure", self.second_table)

        def fail_second_and_restore(source, destination):
            if destination == self.second_table:
                raise commit_error
            if Path(source).read_bytes() == b"original grove table\n":
                raise OSError(errno.EACCES, "injected restoration failure", destination)
            real_replace(source, destination)

        errors = StringIO()
        with (patch("generate.os.replace", side_effect=fail_second_and_restore),
              redirect_stderr(errors), self.assertRaises(OSError) as caught):
            self.session.write()
        self.assertIs(caught.exception, commit_error)
        backups = set(self.first_table.parent.iterdir()) - {self.first_table}
        self.assertEqual(len(backups), 1)
        backup, = backups
        self.assertEqual(backup.read_bytes(), b"original grove table\n")
        self.assertEqual(stat.S_IMODE(backup.stat().st_mode), 0o640)
        self.assertIn(str(backup), errors.getvalue())
        self.assertFalse(self.second_table.parent.exists())
        self.assertEqual(self.out.getvalue(), "")

    def test_unknown_replacement_outcome_keeps_backup_and_restores_other_tables(self):
        self.second_table.parent.mkdir()
        self.second_table.write_bytes(b"original marsh table\n")
        first, second = (path.stat().st_ino for path in (self.first_table, self.second_table))
        replace, stat_path, lstat_path = os.replace, Path.stat, Path.lstat
        failure = OSError(errno.EIO, "injected replacement failure", self.second_table)
        failed_source = None

        def fail_after_rename(source, destination):
            nonlocal failed_source
            replace(source, destination)
            if destination == self.second_table and not source.name.endswith(".original"):
                failed_source = source
                raise failure

        def refuse_probe(original):
            def inspect(path, *args, **kwargs):
                if failed_source is not None and path in {self.second_table, failed_source}:
                    raise PermissionError(errno.EACCES, "injected inspection failure", path)
                return original(path, *args, **kwargs)
            return inspect

        errors = StringIO()
        with (patch("generate.os.replace", side_effect=fail_after_rename),
              patch.object(Path, "stat", refuse_probe(stat_path)),
              patch.object(Path, "lstat", refuse_probe(lstat_path)),
              redirect_stderr(errors), self.assertRaises(OSError) as caught):
            self.session.write()

        self.assertIs(caught.exception, failure)
        self.assert_first_unchanged()
        self.assertEqual(self.first_table.stat().st_ino, first)
        self.assertIn(b"marsh::total", self.second_table.read_bytes())
        backup, = self.second_table.parent.glob(".coverage-*.original")
        self.assertEqual((backup.read_bytes(), backup.stat().st_ino), (b"original marsh table\n", second))
        self.assertIn(str(backup), errors.getvalue())
        self.assertIn("injected inspection failure", errors.getvalue())

    def test_one_backup_cleanup_refusal_fails_after_publishing(self):
        self.second_table.parent.mkdir()
        self.second_table.write_bytes(b"original marsh table\n")
        unlink = Path.unlink
        denied = []

        def refuse_once(path, *args, **kwargs):
            if path.name.endswith(".original") and not denied:
                denied.append(path)
                raise PermissionError(errno.EACCES, "injected backup cleanup refusal", path)
            return unlink(path, *args, **kwargs)

        with patch.object(Path, "unlink", refuse_once), self.assertRaises(OSError) as failure:
            self.session.write()

        backup, = denied
        self.assertIn("injected backup cleanup refusal", str(failure.exception))
        self.assertIn(str(backup), str(failure.exception))
        self.assertIn(str(self.first_table), str(failure.exception))
        self.assertIn(str(self.second_table), str(failure.exception))
        self.assertEqual(set(self.first_table.parent.iterdir()), {self.first_table, backup})
        self.assertEqual(backup.read_bytes(), b"original grove table\n")
        self.assertEqual(list(self.second_table.parent.iterdir()), [self.second_table])
        self.assertIn(b"grove::total", self.first_table.read_bytes())
        self.assertIn(b"marsh::total", self.second_table.read_bytes())
        self.assertEqual(self.out.getvalue(), "")

    def test_persistent_backup_cleanup_refusal_fails_the_check(self):
        self.second_table.parent.mkdir()
        self.second_table.write_bytes(b"original marsh table\n")
        self.second_table.chmod(0o600)
        unlink = Path.unlink
        denied = []

        def refuse_backups(path, *args, **kwargs):
            if path.name.endswith(".original"):
                denied.append(path)
                raise PermissionError(errno.EACCES, "persistent backup cleanup refusal", path)
            return unlink(path, *args, **kwargs)

        result = {"mode": "comparison", "review": [], "refusals": [],
                  "phases": [{"id": "proofs", "required": True}]}
        args = SimpleNamespace(phase=None, write=True)
        modules = {
            "boundary_pipeline": SimpleNamespace(plan=lambda *_: []),
            "proof_pipeline": SimpleNamespace(Session=lambda *_: self.session),
        }
        with (patch.object(Path, "unlink", refuse_backups),
              patch.object(pipeline, "module", side_effect=lambda name, _: modules[name]),
              patch.object(self.session, "run", return_value={})):
            status = pipeline.run(None, args, result, {}, None)

        self.assertEqual(status, 1)
        refusal, = result["refusals"]
        self.assertEqual(refusal["detail"].count("persistent backup cleanup refusal"), 2)
        self.assertEqual(len(denied), 2)
        self.assertEqual({path.parent for path in denied}, {self.first_table.parent, self.second_table.parent})
        for table, function, original, mode in (
            (self.first_table, b"grove::total", b"original grove table\n", 0o640),
            (self.second_table, b"marsh::total", b"original marsh table\n", 0o600),
        ):
            backup, = set(table.parent.iterdir()) - {table}
            self.assertIn(backup, denied)
            self.assertIn(str(backup), refusal["detail"])
            self.assertIn(str(table), refusal["detail"])
            self.assertEqual(backup.read_bytes(), original)
            self.assertEqual(stat.S_IMODE(backup.stat().st_mode), mode)
            self.assertIn(function, table.read_bytes())
            self.assertEqual(stat.S_IMODE(table.stat().st_mode), 0o644)
        self.assertEqual(self.out.getvalue(), "")

    def test_later_unverified_row_does_not_write_any_table(self):
        self.session.prepared["marsh"].rows[0]["status"] = CLAIM
        with self.assertRaises(Refusal) as failure:
            self.session.write()
        self.assertEqual(failure.exception.code, "PROOF-MISSING")
        self.assertFalse(self.second_table.parent.exists())
        self.assert_first_unchanged()

    def test_failed_check_skips_coverage_writing(self):
        result = {"mode": "comparison", "review": [], "refusals": [],
                  "phases": [{"id": name, "required": True} for name in ("proofs", "product")]}
        args = SimpleNamespace(phase=None, write=True)
        failure = Refusal("TOOL-FAILED", "fixture product check failed")
        modules = {
            "boundary_pipeline": SimpleNamespace(plan=lambda *_: []),
            "proof_pipeline": SimpleNamespace(Session=lambda *_: self.session),
        }
        with (patch.object(pipeline, "module", side_effect=lambda name, _: modules[name]),
              patch.object(self.session, "run", return_value={}),
              patch.object(pipeline.product, "run", side_effect=failure)):
            status = pipeline.run(None, args, result, {}, None)
        self.assertEqual(status, 1)
        self.assertEqual([item["code"] for item in result["refusals"]], ["TOOL-FAILED"])
        self.assertFalse(self.second_table.parent.exists())
        self.assert_first_unchanged()

    def test_single_table_api_keeps_existing_behavior(self):
        with self.assertRaises(FileNotFoundError):
            replace(self.second, [])
        self.assertFalse(self.second_table.parent.exists())
        replace(self.first, [{"function": "grove::total", "status": "proved"}])
        self.assertIn(b"grove::total", self.first_table.read_bytes())
        self.assertEqual(stat.S_IMODE(self.first_table.stat().st_mode), 0o644)
        self.assertEqual(list(self.first_table.parent.iterdir()), [self.first_table])
        self.assertEqual(self.out.getvalue(), f"Wrote {self.first_table}\n")
