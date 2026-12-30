"""Regression cases for fixed-value registration and replay evidence."""
from copy import deepcopy
import difflib
import json
from pathlib import Path
import shutil
import tempfile
import time
import unittest
from types import SimpleNamespace

from mutation_assertions import (
    CORE_MACROS, AssertionSite, assertion_origin, assertion_site, has_clippy_condition,
)
from mutation_paths import Package
from mutation_replay import Replay, matching_diagnostic, original_edit, tree_hashes, verify_original_error
from mutation_values import FILENAME, MARKER, expression, read_controls, sha256, supported
from refusals import Refusal


FILE = "crates/sample/src/lib.rs"
SOURCE = "pub fn bounds() -> Bounds {\n    bounds_from_input()\n}\n"
GENERATED = "Default::default()"
NAME = f"{FILE}:2:5: replace bounds -> Bounds with {GENERATED}"
TEST = "sample::boundary$bounds_preserve_limits"
COMMAND = ["cargo", "nextest", "run", "--no-run", "--locked", "--cargo-message-format=json"]


def span(start, end):
    return dict(start=dict(line=start[0], column=start[1]), end=dict(line=end[0], column=end[1]))


def candidate():
    return {
        "name": NAME, "file": FILE, "package": "sample", "genre": "FnValue", "replacement": GENERATED,
        "function": {"function_name": "bounds", "return_type": "-> Bounds", "span": span((1, 1), (3, 2))},
        "span": span((2, 5), (2, 24)),
    }


class UnitResultCandidates(unittest.TestCase):
    """Only the pinned whole-body edits and their own compiler locations qualify."""

    def example(self, method):
        alias = "Reply"
        callee = alias + "::" + method
        expression = "[()]" if method == "from_iter" else "()"
        generated = f"{callee}({expression})"
        lines = ["fn handle() -> Reply<()> {", f"    {generated}{MARKER}", "}"]
        mutant = candidate()
        mutant["replacement"] = generated
        mutant["function"]["return_type"] = "-> Reply<()>"
        mutant["name"] = f"{FILE}:2:5: replace handle -> Reply<()> with {generated}"

        def site(token, label, primary, line=2, start=0):
            source = lines[line - 1]
            first = source.index(token, start) + 1
            end = first + len(token)
            return dict(file_name=FILE, is_primary=primary, expansion=None, label=label,
                        line_start=line, line_end=line, column_start=first, column_end=end,
                        text=[dict(text=source, highlight_start=first, highlight_end=end)])

        if method == "new":
            code = "E0599"
            text = ("no variant, associated function, or constant named `new` found for enum "
                    "`Result<T, E>` in the current scope")
            spans = [site("new", "variant, associated function, or constant not found in `Result<_, Fault>`", True)]
        elif method == "from_iter":
            code = "E0271"
            text = "type mismatch resolving `<[(); 1] as IntoIterator>::Item == Result<_, Fault>`"
            spans = [site(expression, "expected `Result<_, Fault>`, found `()`", True),
                     site(callee, "required by a bound introduced by this call", False)]
        else:
            code = "E0308"
            text = "mismatched types"
            spans = [site(expression, "expected `Result<(), Fault>`, found `()`", True),
                     site(callee, "arguments to this function are incorrect", False),
                     site("Reply<()>", "this return type influences the call expression's return type", False, 1)]
        return dict(code=dict(code=code), message=text, spans=spans), mutant, lines

    def test_generated_units_are_eligible_for_a_registered_replay_only(self):
        for method in ("new", "from", "from_iter"):
            message, mutant, lines = self.example(method)
            with self.subTest(method=method):
                self.assertTrue(supported(mutant["replacement"]))
                self.assertTrue(matching_diagnostic(message, mutant, lines))
        for expr in ("Reply::from(0)", "Reply::from_iter([])", "Reply::new((1,))", "Reply::from(f())"):
            self.assertFalse(supported(expr))

    def test_unrelated_type_or_constructor_errors_are_refused(self):
        for method in ("new", "from", "from_iter"):
            msg, mutant, lines = self.example(method)
            for change in (dict(genre="BinaryOperator"), dict(function=dict(mutant["function"], return_type="-> Other<()>")),
                           dict(function=dict(mutant["function"], return_type="-> Reply<u8>"))):
                with self.subTest(method=method, change=change):
                    self.assertFalse(matching_diagnostic(msg, dict(mutant, **change), lines))
            for change in (dict(message="unrelated error"), dict(code=dict(code="E0277")),
                           dict(spans=[]), dict(spans=msg["spans"] * 2)):
                self.assertFalse(matching_diagnostic(dict(msg, **change), mutant, lines))
            for index, original in enumerate(msg["spans"]):
                for change in (dict(label="expected `Other`, found `()`"), dict(line_start=0), dict(column_end=1),
                               dict(file_name="other.rs"), dict(expansion={}), dict(text=[]),
                               dict(line_end=True), dict(column_start=False),
                               dict(is_primary=not original["is_primary"])):
                    spans = list(msg["spans"])
                    spans[index] = dict(original, **change)
                    with self.subTest(method=method, index=index, change=change):
                        self.assertFalse(matching_diagnostic(dict(msg, spans=spans), mutant, lines))
                self.assertFalse(matching_diagnostic(
                    dict(msg, spans=msg["spans"][:index] + msg["spans"][index + 1:]), mutant, lines))
            stale = lines.copy()
            stale[1] = stale[1].replace("Reply", "Other")
            self.assertFalse(matching_diagnostic(msg, mutant, stale))


class FixedValues(unittest.TestCase):
    def test_rendering_never_interprets_string_as_rust_source(self):
        self.assertEqual(
            expression({"ok": {"tuple": [{"none": True}, {"string": '"; panic!("x")\\\n☃'}]}}),
            r'::core::result::Result::Ok((::core::option::Option::None, ::std::string::String::from("\"; panic!(\"x\")\\\n\u{2603}")))',
        )

    def test_executable_forms_and_diverging_keywords_refuse(self):
        for value in (
            {"variant": "return::value"}, {"variant": "unreachable!()"}, {"record": {"path": "panic!()", "fields": {}}},
            {"expr": "loop {}"}, {"call": "abort"}, {"argument": "input"}, {"some": None}, {"err": "a", "ok": "b"},
            {"tuple": [0] * 17}, 2**64, -2**63 - 1, {"none": 1},
        ):
            with self.subTest(value=value), self.assertRaises(Refusal) as error:
                expression(value)
            self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_a_variant_is_a_constructor_and_cannot_read_a_constant(self):
        self.assertEqual(expression({"variant": "Phase::Waiting"}), "Phase::Waiting {}")

    def test_wrapper_duplicate_and_stale_path_are_refused(self):
        first = {
            "function": "bounds", "file": FILE, "function_sha256": "a" * 64, "generated": GENERATED,
            "value": {"ok": 1}, "test": TEST, "reason": "Replace the successful result with a fixed number.",
        }
        with tempfile.TemporaryDirectory() as folder:
            package = Package(Path(folder).resolve(), "sample", Path("crates/sample"), ())
            registry = package.directory / FILENAME
            registry.parent.mkdir(parents=True)
            self.assertEqual(read_controls(package), (None, {}))
            for rows in (
                [first, first],
                [first, dict(first, generated="Ok(Default::default())")],
                [dict(first, file="crates/sample/src/../src/lib.rs")],
                [dict(first, generated="Some(Default::default())", value={"none": True})],
            ):
                registry.write_text(json.dumps({"version": 1, "replacements": rows}))
                with self.subTest(rows=rows), self.assertRaises(Refusal) as error:
                    read_controls(package)
                self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_typed_controls_can_project_an_indexed_parameter(self):
        with tempfile.TemporaryDirectory() as folder:
            package = Package(Path(folder).resolve(), "sample", Path("crates/sample"), ())
            registry = package.directory / FILENAME
            registry.parent.mkdir(parents=True)

            def render(value, generated=GENERATED, params=("key", "data", "state"), **changes):
                row = dict(function="item", file=FILE, function_sha256=sha256(SOURCE.strip()), generated=generated,
                           test=TEST, reason="Return the specified payload.", value=value)
                registry.write_text(json.dumps({"version": 1, "replacements": [row]}))
                attrs = dict(text=SOURCE, expansion="", parameters=params, file="lib.rs")
                fn = SimpleNamespace(**{**attrs, **changes})
                _, controls = read_controls(package, {"item": fn})
                return controls[("item", FILE, generated)]

            slot = {"parameter": 1}
            self.assertEqual(render(slot).expression, "data")
            self.assertEqual(render(slot, params=("a", "other")).expression, "other")
            record = {"record": {"path": "Message::Read", "fields": {"0": slot}}}
            self.assertEqual(render(record).expression, "Message::Read { 0: data }")
            self.assertEqual(render({"array": [slot]}).expression, "[data]")
            self.assertEqual(render({"ok": slot}, f"Ok({GENERATED})").expression,
                             "::core::result::Result::Ok(data)")
            for arity in (2, 3, 8, 16):
                generated = "(" + ", ".join([GENERATED] * arity) + ")"
                value = {"tuple": [slot] + [0] * (arity - 1)}
                self.assertEqual(render(value, generated).expression,
                                 "(" + ", ".join(["data"] + ["0"] * (arity - 1)) + ")")
                for wrong in (slot, {"tuple": [0]}, {"tuple": []}, None):
                    with self.subTest(value=wrong), self.assertRaises(Refusal):
                        render(wrong, generated)
            for bad in (False, -1, 3, 1.0, "data", "a()", None, {"parameter": 1}):
                with self.subTest(index=bad), self.assertRaises(Refusal):
                    render({"parameter": bad})
            for options in (
                dict(params=()), dict(params=("key", "_")), dict(params=("key", "panic!()")),
                dict(params=("key", "data.field")), dict(params=("key", "(a, b)")),
                dict(params=("key", "return")), dict(params=("x", "x")), dict(file="other.rs"),
                dict(expansion="macro!()"), dict(text="changed signature"),
            ):
                with self.subTest(options=options), self.assertRaises(Refusal):
                    render(slot, **options)
            with self.assertRaises(Refusal):
                render({"tuple": [0, 0]}, "(Default::default(), f())")
            with self.assertRaises(Refusal):
                render(slot, "Some(Default::default())")


class NestedReplay(unittest.TestCase):
    def test_nested_control_copy_and_assertion_use_the_manifest_directory(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            package = Package(root / "api", "sample", Path("crates/outer/parts/leaf-dir"), ())
            source = package.relative / "src/lib.rs"
            witness = package.relative / "tests/boundary.rs"
            registration = package.directory / FILENAME
            row = {
                "function": "bounds", "file": source.as_posix(), "function_sha256": "a" * 64,
                "generated": GENERATED, "value": {"ok": 1}, "test": TEST, "reason": "Fixed result.",
            }
            files = {
                Path("Cargo.toml"): "", Path("Cargo.lock"): "",
                package.relative / "Cargo.toml": "", source: SOURCE,
                witness: "    assert_eq!(bounds(), expected());\n",
                package.relative / FILENAME: json.dumps({"version": 1, "replacements": [row]}),
            }
            for file, content in files.items():
                path = package.workspace / file
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            _, controls = read_controls(package)
            self.assertIn(("bounds", source.as_posix(), GENERATED), controls)
            for bad in (dict(row, test=TEST.replace("sample", "leaf-dir")),
                        dict(row, file="crates/sample/src/lib.rs")):
                registration.write_text(json.dumps({"version": 1, "replacements": [bad]}))
                with self.assertRaises(Refusal) as error:
                    read_controls(package)
                self.assertEqual(error.exception.code, "MUT-BUILD")
            registration.write_text(files[package.relative / FILENAME])
            scratch = root / "scratch"
            workspace = scratch / "cargo-mutants-api-test.tmp"
            shutil.copytree(package.workspace, workspace)
            replay = Replay(package=package, scratch=scratch, output=root / "mutants.out",
                            env={}, invocation=[], deadline=time.monotonic() + 10, report={},
                            functions={}, wanted={}, controls=controls, cargo_args=[], test_args=[])
            replay.open_copy()
            self.assertEqual(replay.manifest, workspace / package.relative / "Cargo.toml")
            artifact = {"reason": "compiler-artifact", "manifest_path": str(replay.manifest),
                        "package_id": "sample-id", "executable": "/target/test",
                        "target": {"kind": ["test"], "name": "boundary"}, "fresh": False}
            foreign = dict(artifact, manifest_path=str(workspace / "crates/sample/Cargo.toml"))
            self.assertEqual(replay.witness_artifact([foreign, artifact], "boundary", "test"), artifact)
            for file, expected in (
                (witness.as_posix(), AssertionSite(witness.as_posix(), 1, 5, "assert_eq")),
                ("tests/boundary.rs", AssertionSite(witness.as_posix(), 1, 5, "assert_eq")),
                ("crates/outer/tests/boundary.rs", None),
                ("tests/../tests/boundary.rs", None),
            ):
                failure = (f"thread 'bounds_preserve_limits' panicked at {file}:1:5:\n"
                           "assertion `left == right` failed\n")
                with self.subTest(file=file):
                    self.assertEqual(assertion_site(failure, TEST, package, workspace, replay.snapshot), expected)
            (workspace / witness).unlink()
            with self.assertRaises(Refusal) as error:
                replay.open_copy()
            self.assertEqual(error.exception.code, "MUT-BUILD")


class OriginalEvidence(unittest.TestCase):
    def setUp(self):
        self.mutant = candidate()
        self.function = SimpleNamespace(start=1, end=3, body=1, expansion="")
        self.original = SOURCE.replace("bounds_from_input()", GENERATED + MARKER)
        self.diff = "".join(difflib.unified_diff(
            SOURCE.splitlines(True), self.original.splitlines(True), FILE, f"replace bounds -> Bounds with {GENERATED}",
        ))
        self.manifest = Path("/scratch/api/crates/sample/Cargo.toml")
        self.target = {"name": "custom_lib", "kind": ["lib"], "src_path": str(self.manifest.parent / "src/lib.rs")}
        byte = len(self.original.split("\n")[0].encode()) + 5
        self.error = {
            "target": self.target, "package_id": "sample-id",
            "reason": "compiler-message", "manifest_path": str(self.manifest), "message": {
                "level": "error", "code": {"code": "E0277"},
                "message": "the trait bound `Bounds: Default` is not satisfied",
                "spans": [{
                    "is_primary": True, "file_name": FILE, "expansion": None,
                    "byte_start": byte, "byte_end": byte + len(GENERATED),
                    "line_start": 2, "line_end": 2, "column_start": 5, "column_end": 23,
                    "text": [{"text": f"    {GENERATED}{MARKER}", "highlight_start": 5, "highlight_end": 23}],
                }],
            },
        }

    def verify(self, *messages, prose="", finished=True, replay=None):
        prefix = f"\n*** {NAME}\n\n*** mutation diff:\n{self.diff}\n\n*** {' '.join(COMMAND)}\n"
        rows = [*messages]
        if finished:
            rows.append({"reason": "build-finished", "success": False})
        log = prefix + "".join(json.dumps(row) + "\n" for row in rows) + prose + "\n*** result: Failure(101)\n"
        if replay is None:
            replay = [self.error, {"reason": "build-finished", "success": False}]
        return verify_original_error(log, self.diff, self.mutant, self.original, self.manifest, COMMAND, replay)

    def test_exact_body_and_structured_compiler_error(self):
        after, first, last = original_edit(self.mutant, self.function, SOURCE, self.diff)
        self.assertEqual(after, self.original)
        self.assertEqual(SOURCE[first:last], "bounds_from_input()")
        self.assertEqual(self.verify(self.error), ["E0277"])

    def test_diagnostics_must_match_an_independent_build_of_the_same_edit(self):
        finished = {"reason": "build-finished", "success": False}
        altered = deepcopy(self.error)
        altered["message"]["message"] = "the trait bound `Other: Default` is not satisfied"
        changed_label = deepcopy(self.error)
        changed_label["message"]["spans"][0]["label"] = "a different label"
        for changed in (
            altered, changed_label, dict(self.error, package_id="other"),
            dict(self.error, target=dict(self.target, name="other")),
            dict(self.error, target=dict(self.target, kind=["test"])),
            dict(self.error, target=dict(self.target, src_path="/outside.rs")),
        ):
            with self.subTest(event=changed):
                for first, second in ((self.error, changed), (changed, self.error)):
                    with self.assertRaises(Refusal) as error:
                        self.verify(first, replay=[second, finished])
                    self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_nested_compiler_notes_and_locations_are_part_of_the_error(self):
        finished = {"reason": "build-finished", "success": False}
        original = deepcopy(self.error)
        child = {"message": "expected Bounds", "level": "note", "children": [],
                 "spans": deepcopy(original["message"]["spans"])}
        original["message"]["children"] = [child]
        reordered = dict(reversed(list(original.items())))
        self.assertEqual(self.verify(original, replay=[reordered, finished]), ["E0277"])
        where = child["spans"][0]
        for children in (
            [], [child, child], [dict(child, message="expected Other")],
            [dict(child, spans=[dict(where, line_start=3)])],
            [dict(child, spans=[dict(where, is_primary=1)])],
            [dict(child, children=[dict(child, message="extra help")])],
        ):
            changed = deepcopy(original)
            changed["message"]["children"] = children
            for first, second in ((original, changed), (changed, original)):
                with self.subTest(children=children, first=first):
                    with self.assertRaises(Refusal) as error:
                        self.verify(first, replay=[second, finished])
                    self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_incomplete_successful_and_duplicate_failure_records_refuse(self):
        finished = {"reason": "build-finished", "success": False}
        for repeat in ([], [self.error], [finished], [self.error, dict(finished, success=True)],
                       [self.error, self.error, finished], [self.error, finished, finished]):
            with self.subTest(repeat=repeat), self.assertRaises(Refusal) as error:
                self.verify(self.error, replay=repeat)
            self.assertEqual(error.exception.code, "MUT-BUILD")
        with self.assertRaises(Refusal):
            self.verify(self.error, self.error, replay=[self.error, self.error, finished])

    def test_source_offsets_are_utf8_bytes_in_both_builds(self):
        self.original = self.original.replace("    Default", " β  Default")
        error = deepcopy(self.error)
        site = error["message"]["spans"][0]
        site["text"][0]["text"] = self.original.split("\n")[1]
        finish = {"reason": "build-finished", "success": False}
        for key in ("byte_start", "byte_end"):
            site[key] += 1
        self.assertEqual(self.verify(error, replay=[error, finish]), ["E0277"])
        for key in ("byte_start", "byte_end"):
            for value in (None, False, site[key] - 1, float(site[key])):
                invalid = deepcopy(error)
                span = invalid["message"]["spans"][0]
                if value is None:
                    del span[key]
                else:
                    span[key] = value
                with self.subTest(key=key, value=value), self.assertRaises(Refusal) as failure:
                    self.verify(invalid, replay=[invalid, finish])
                self.assertEqual(failure.exception.code, "MUT-BUILD")

    def test_stale_diff_and_nested_source_refuse(self):
        for function, diff in (
            (self.function, self.diff.replace("-    bounds_from_input()", "-    changed_body()")),
            (self.function, self.diff.replace("+++ replace bounds", "+++ replace another_function")),
            (self.function, self.diff + "@@ -1 +1 @@\n"),
            (SimpleNamespace(start=1, end=3, body=1, expansion="macro!()"), self.diff),
        ):
            with self.subTest(function=function, diff=diff), self.assertRaises(Refusal) as error:
                original_edit(self.mutant, function, SOURCE, diff)
            self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_unrelated_failure_and_missing_compiler_receipt_refuse(self):
        cases = (
            ([], "", True),
            ([self.error, dict(self.error, manifest_path="/another/crate/Cargo.toml")], "", True),
            ([self.error], "error: failed to spawn rustc\n", True),
            ([self.error], "error: internal compiler error\n", True),
            ([self.error], "", False),
        )
        for rows, prose, finished in cases:
            with self.subTest(rows=len(rows), prose=prose, finished=finished), self.assertRaises(Refusal) as error:
                self.verify(*rows, prose=prose, finished=finished)
            self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_invalid_compiler_event_order_and_severity_refuse(self):
        finished = {"reason": "build-finished", "success": False}
        malformed = dict(self.error, message=dict(self.error["message"], level="fatal"))
        cases = {"event after completion": [finished, self.error],
                 "unknown severity": [self.error, malformed, finished]}
        for name, events in cases.items():
            with self.subTest(name=name):
                with self.assertRaises(Refusal) as error:
                    self.verify(*events, finished=False)
                self.assertEqual(error.exception.code, "MUT-BUILD")

    def test_libtest_failure_at_the_named_external_assertion(self):
        file = "crates/sample/tests/boundary.rs"
        source = (
            "fn bounds_preserve_limits() {\n"
            "    assert_eq!(bounds(), expected());\n"
            '    panic!("assertion failed: bad bounds");\n'
            "}\n"
        )
        snapshot = {Path(file): sha256(source)}
        text = f"thread 'bounds_preserve_limits' (42) panicked at {file}:2:5:\nassertion `left == right` failed\n"
        with tempfile.TemporaryDirectory() as folder:
            workspace = Path(folder).resolve()
            package = Package(workspace, "sample", Path("crates/sample"), ())
            path = workspace / file
            path.parent.mkdir(parents=True)
            path.write_text(source)
            self.assertEqual(assertion_site(text, TEST, package, workspace, snapshot),
                             AssertionSite(file, 2, 5, "assert_eq"))
            for output in (
                text.replace(file, FILE),
                text.replace("assertion `left == right` failed", "trap"),
                text.replace("bounds_preserve_limits", "another_case"),
                text.replace(":2:5:", ":200:5:"),
                text.replace(":2:5:", ":2:6:"),
                text.replace(":2:5:", ":3:5:").replace("assertion `left == right` failed", "assertion failed: bad bounds"),
                text + text,
            ):
                with self.subTest(output=output):
                    self.assertIsNone(assertion_site(output, TEST, package, workspace, snapshot))
            path.write_text(source + "\n")
            with self.assertRaises(Refusal) as error:
                assertion_site(text, TEST, package, workspace, snapshot)
            self.assertEqual(error.exception.code, "MUT-SETUP")

    def test_compiler_binds_the_standard_definition_to_the_exact_target_and_call(self):
        directory = Path("crates/outer/parts/leaf-dir")
        site = AssertionSite((directory / "tests/boundary.rs").as_posix(), 5, 5, "assert_eq")
        artifact = {
            "manifest_path": f"/scratch/api/{directory}/Cargo.toml",
            "package_id": "sample-id",
            "target": {"kind": ["test"], "name": "boundary"},
        }
        definition = {"file_name": CORE_MACROS, "line_start": 42, "column_start": 1, "expansion": None}
        call = {"file_name": site.file, "line_start": site.line, "column_start": site.column,
                "expansion": None}

        def diagnostic(defined_at=definition, called_at=call, **changes):
            return {
                **artifact, "reason": "compiler-message", **changes,
                "message": {
                    "level": "warning",
                    "code": {"code": "clippy::disallowed_methods"},
                    "message": "use of a disallowed method `core::panicking::assert_failed`",
                    "spans": [{"is_primary": True, "expansion": {
                        "def_site_span": defined_at, "span": called_at,
                    }}],
                },
            }

        real = diagnostic()
        package = Package(Path("/scratch/api"), "sample", directory, ())
        expected = {"method": "core::panicking::assert_failed", "definitions": [definition]}
        for event in (real, diagnostic(called_at=dict(call, file_name="tests/boundary.rs"))):
            self.assertEqual(assertion_origin([event], artifact, site, package), expected)
        for events in (
            [],
            [real, real],
            [diagnostic(defined_at=dict(definition, file_name=site.file))],
            [diagnostic(defined_at=dict(definition, line_start=98))],
            [diagnostic(called_at=dict(call, column_start=6))],
            [diagnostic(called_at=dict(call, file_name="crates/outer/tests/boundary.rs"))],
            [diagnostic(called_at=dict(call, expansion={"span": call}))],
            [diagnostic(target={"kind": ["test"], "name": "other"})],
            [diagnostic(package_id="other-id")],
        ):
            with self.subTest(events=events):
                self.assertIsNone(assertion_origin(events, artifact, site, package))

    def test_clippy_condition_guard_is_scoped_to_the_registered_target(self):
        artifact = {
            "manifest_path": "/scratch/api/crates/sample/Cargo.toml",
            "package_id": "sample-id",
            "target": {"kind": ["test"], "name": "boundary"},
        }
        event = {
            **artifact, "reason": "compiler-message",
            "message": {"code": {"code": "unexpected_cfgs"}, "spans": [
                {"is_primary": True, "text": [
                    {"text": "#[cfg(not(clippy))]", "highlight_start": 11, "highlight_end": 17},
                ]},
            ]},
        }
        self.assertTrue(has_clippy_condition([event], artifact))
        self.assertFalse(has_clippy_condition([dict(event, target={"name": "another_test"})], artifact))

    def test_comparison_panic_must_come_from_the_assertion_branch(self):
        site = AssertionSite("crates/sample/tests/boundary.rs", 5, 5, "assert_eq")
        output = (
            "assertion `left == right` failed\n"
            "stack backtrace:\n"
            "   0: __rustc::rust_begin_unwind\n"
            "   1: core::panicking::panic_fmt\n"
            "             at library/core/src/panicking.rs:80:14\n"
            "   2: core::panicking::assert_failed_inner\n"
            "   3: core::panicking::assert_failed::<i32, i32>\n"
            "   4: boundary::bounds_preserve_limits\n"
        )
        self.assertTrue(site.has_assertion_backtrace(output, "boundary", "bounds_preserve_limits"))
        for invalid in (
            output.replace("core::panicking::assert_failed_inner", "sample::compare"),
            output.replace("boundary::bounds_preserve_limits", "boundary::wrong_case"),
            output.replace("   3:", "   4:"),
            output.replace("stack backtrace:", "some output:"),
        ):
            with self.subTest(output=invalid):
                self.assertFalse(site.has_assertion_backtrace(invalid, "boundary", "bounds_preserve_limits"))

    def test_scratch_snapshot_refuses_links_and_tracks_new_files(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(SOURCE)
            until = time.monotonic() + 5
            before = tree_hashes(root, until)
            (root / "src/new.rs").write_text(SOURCE)
            self.assertNotEqual(before, tree_hashes(root, until))
            (root / "link.rs").symlink_to(root / "src/lib.rs")
            with self.assertRaises(Refusal) as error:
                tree_hashes(root, until)
            self.assertEqual(error.exception.code, "MUT-BUILD")


if __name__ == "__main__":
    unittest.main()
