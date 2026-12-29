"""Keep a complete source contract at the typed Verus call site."""

from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from generate import generate
from inventory import Function, Inventory, SourceAnnotations, conditions, source_annotations, source_markers
from refusals import Refusal
from review import Review


ATTRIBUTE = """#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures keep(
    r, [value, (value + 1)][0],
)))]"""


class ProofAttributes(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        (self.root / "src").mkdir()
        (self.root / "formal/client").mkdir(parents=True)
        (self.root / "formal/client/client.rs").write_text(
            "assert(keep(r, value)); // checks keep with caller in round_trip\n")

    def read(self, prefix, attribute=ATTRIBUTE, *, layout=None):
        body = "pub fn copy(value: u8) -> u8 { value }"
        text = prefix + attribute + "\n" + body
        (self.root / "src/lib.rs").write_text(text)
        lines = text.splitlines()
        start = len(lines)
        site = next(i for i, line in enumerate(lines, 1) if "keep(" in line)
        column = lines[site - 1].index("keep(") + 1
        end_column = lines[start - 2].rindex(")))]") + 2
        fn = Function("lib.rs", start, start, start, body)
        source_markers(fn, source_annotations(text))
        # Keep the list boundaries and typed call shape from the VIR printer.
        log = (f'\n(@ "src/lib.rs:{start}:1" (Function :name (Fun :path sample::copy ) '
               f':ensure ( tuple ((@@ "src/lib.rs:{site}:{column}: {start - 1}:{end_column} (#0)" '
               '(> Call :target (CallTarget Fun '
               '(CallTargetKind Static ) (Fun :path sample::keep ) () () ) :args ()) (Typ Bool))) () ) '
               ':returns None))')
        if layout:
            log = layout(log)
        inv = conditions(self.root / "src", Inventory({"copy": fn}), log, "sample")
        return fn, generate(self.root, inv, package_name="sample")[0]

    def test_wrapped_function_paths_preserve_claim_and_reference_count(self):
        def wrapped(log):
            log += '\n( Fun :path sample::copy )'
            return log.replace('(Fun :path', '(\n          Fun :path')

        fn, row = self.read("// Rule — Preserve the input.\n", layout=wrapped)
        self.assertEqual(fn.predicate, "keep")
        self.assertEqual(row["predicate"], "keep")
        self.assertFalse(fn.can_omit_statement)

    def test_wrapping_does_not_promote_a_dynamic_call_or_an_incomplete_path(self):
        for old, new in (
            ('Static ) (Fun', 'Dynamic ) (\n Fun'),
            ('(Fun :path sample::keep )', '(\n Fun :path sample::keep other )'),
        ):
            with self.subTest(old=old), self.assertRaisesRegex(Refusal, "missing or conditional claim"):
                self.read("// Rule — Preserve the input.\n", layout=lambda value: value.replace(old, new))

    def test_keeps_whole_statement_and_rule(self):
        fn, row = self.read("// Rule — Preserve the input.\n")
        self.assertEqual(row["decision"], "Preserve the input.")
        self.assertEqual(fn.statement, ATTRIBUTE)
        self.assertEqual(row["kind"], "deciding")

    def test_projection_skips_whole_adjacent_attributes(self):
        prefix = ('// Projection — Return the field.\n'
                  '#[doc = r#"a ] )\n// Rule — Inside a string."#]\n'
                  '#[allow( /* ] /* ) */ */ dead_code,\n unused_variables)]\n')
        fn, row = self.read(prefix)
        self.assertEqual(row["kind"], "no decision")
        self.assertEqual(row["decision"], "Return the field.")
        self.assertNotIn("Inside a string", fn.docs)

    def test_does_not_cross_a_gap_or_item(self):
        for separator in ("\n", "fn other() {}\n", "#[inline] fn other() {}\n"):
            with self.subTest(separator=separator):
                fn, _ = self.read("// Projection — Other item.\n" + separator)
                self.assertNotIn("Other item", fn.docs)

    def test_later_line_changes_require_review(self):
        prefix = "// Rule — Preserve the input.\n"
        before, old = self.read(prefix)
        after, new = self.read(prefix, ATTRIBUTE.replace("+ 1", "+ 2"))
        review = Review()
        controls = review.compare(self.root, self.root, Inventory({"copy": after}), Inventory({"copy": before}),
                                  [new], [old], package_name="sample", root=self.root, previous_root=self.root)
        self.assertEqual(controls, {"keep"})
        entry, = [item for item in review.entries if item["kind"] == "statement"]
        self.assertEqual(entry["code"], "RULE-CHANGED")
        self.assertIn("+ 1", entry["old"])
        self.assertIn("+ 2", entry["new"])

    def test_checks_later_lines_for_unsupported_statements(self):
        for change in ("true", "false", "/* hidden */ value", "value // comment\n"):
            with self.subTest(change=change):
                with self.assertRaises(Refusal) as cm:
                    self.read("", ATTRIBUTE.replace("value + 1", change))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_precondition_is_part_of_the_registered_attribute(self):
        def precondition(condition):
            return ATTRIBUTE.replace("ensures keep", f"requires {condition},\n    ensures keep")

        named = precondition("callbacks_ready(value)")
        fn, _ = self.read("// Rule — Preserve the input.\n", named)
        self.assertEqual(fn.statement, named)
        for condition in ("first.ensures((), true)", "first.ensures((), false)",
                          "/* required */ ready(value)", "ready(value) // input\n"):
            with self.subTest(condition=condition):
                with self.assertRaises(Refusal) as cm:
                    self.read("", precondition(condition))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_site_can_be_on_an_interior_line(self):
        attr = ATTRIBUTE.replace("ensures keep", "ensures\n    keep")
        fn, row = self.read("// Rule — Keep it.\n", attr)
        self.assertEqual(fn.statement, attr)
        self.assertEqual(fn.line, 3)
        self.assertEqual(row["decision"], "Keep it.")

    def test_single_line_is_unchanged(self):
        attr = ATTRIBUTE.replace("\n", "")
        fn, row = self.read("// Rule — Keep it.\n", attr)
        self.assertEqual((fn.statement, row["decision"]), (attr, "Keep it."))

    def test_multiple_attributes_on_one_line(self):
        _, row = self.read("// Projection — Return the value.\n#[inline] #[must_use]\n")
        self.assertEqual(row["kind"], "no decision")

    def test_trailing_comment_does_not_disappear(self):
        with self.assertRaises(Refusal) as cm:
            self.read("", ATTRIBUTE.replace("\n", "") + " // annotation")
        self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_conflicting_markers_still_fail(self):
        with self.assertRaises(Refusal) as cm:
            self.read("// Rule — First.\n#[inline]\n// Projection — Second.\n")
        self.assertEqual(cm.exception.code, "INV-MARKER")


class VirConditions(unittest.TestCase):
    PATH = "sample::t%a_long_module_name_for_the_printer::copy"
    RULE = "sample::t%a_long_module_name_for_the_printer::keep"
    SOURCE = "src/lib.rs"

    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        (self.root / "src").mkdir()
        prefix = "// π\n"
        source = (prefix + ATTRIBUTE + "   \n\npub fn copy(value: u8) -> u8 { value }\n"
                  + "// synthetic source positions\n" * 20)
        (self.root / self.SOURCE).write_text(source)
        (self.root / "src/rules.rs").write_text("// synthetic rule positions\n" * 20)
        self.span = (len(prefix.encode()), len((prefix + ATTRIBUTE).encode()))
        self.annotations = SourceAnnotations(
            statements={line: (ATTRIBUTE, self.span) for line in (2, 3, 4)},
            standalone_statements={self.span},
        )
        # Only the independent Rust syntax step is supplied as a fixture.
        self.enterContext(patch("inventory.source_annotations", return_value=self.annotations))

    def run_conditions(self, text, functions=None):
        if functions is None:
            functions = {"copy": Function("lib.rs", 6, 6, 6, "", path=self.SOURCE)}
        return conditions(self.root / "src", Inventory(functions), text, "sample")

    def record(self, *claims, path=None, extra="", body="None"):
        values = " ".join(claims) if claims else self.claim(self.call(self.RULE))
        return (f'\n(@ "{self.SOURCE}:6:1: 6:38 (#0)" (Function :name (Fun :path {path or self.PATH}) '
                f':mode Exec {extra} :ensure ( tuple ({values}) ()) :returns None :decrease () '
                f':decrease_when None :decrease_by None :body {body}))')

    def definition(self, path, first=6):
        return (f'(@ "src/rules.rs:{first}:1: {first}:20 (#0)" (Function :name (Fun :path {path}) '
                f':mode Spec :attrs () :body (@@ "src/rules.rs:{first + 1}:1: {first + 3}:3 (#0)" '
                '(> Const) (Typ Bool))))')

    def claim(self, expression, *, line=3, file=None, column=5, end_column=14, typ="(Typ Bool)"):
        return f'(@@ "{file or self.SOURCE}:{line}:{column}: {line}:{end_column} (#0)" {expression} {typ})'

    def variable(self, name="result", binder=14):
        return f'(VarIdent "{name}" (VarIdentDisambiguate RustcId {binder}))'

    def return_parameter(self, typ="(Typ Bool)"):
        return f':outer_ret (@ "{self.SOURCE}:6:27" (Param :name {self.variable()} :typ {typ}))'

    def call(self, path, *, kind="Static", args=""):
        return (f'(> Call :target (CallTarget Fun (CallTargetKind {kind}) (Fun :path {path}) () ()) '
                f':args ({args}) :post_args None :body None)')

    def closure(self, first, last, ensured, *, key=":ensures", body="None", returns="None",
                params="", param_types="", typ="(Typ Bool)"):
        return (f'(@@ "{self.SOURCE}:{first}:3: {last}:4 (#0)" '
                f'(> NonSpecClosure :params ({params}) :body {body} {key} {ensured} '
                f':ret {returns} :external_spec None) '
                f'(Typ AnonymousClosure ({param_types}) {typ} (ClosureKind FnOnce) 1))')

    def wrap(self, text):
        # Wrap whitespace outside of quoted spans, leaving path atoms intact.
        return "\n  ".join(re.findall(r'"(?:\\.|[^"\\])*"|[^\s()"]+|[()]', text))

    def test_wrapped_record_span_claim_and_specification_match_compact_input(self):
        text = self.record() + "\n" + self.definition(self.RULE)
        for format_name, layout in (("compact", text), ("first record", text.lstrip()), ("wrapped", self.wrap(text))):
            with self.subTest(layout=format_name):
                result = self.run_conditions(layout)
                fn = result.functions["copy"]
                self.assertEqual((fn.predicate, fn.line, fn.statement, fn.statement_span),
                                 ("keep", 3, ATTRIBUTE, self.span))
                self.assertTrue(fn.can_omit_statement)
                self.assertTrue(fn.omission_preferred)
                spec = result.specs["keep"]
                self.assertEqual((spec.path, spec.start, spec.body, spec.end), ("src/rules.rs", 6, 7, 9))

    def test_reference_counts_ignore_quoted_paths_and_keep_wrapped_references(self):
        literal = self.claim(f'(> Const "(Fun :path {self.PATH} )")')
        self.assertTrue(self.run_conditions(self.record(body=literal)).functions["copy"].can_omit_statement)
        reference = self.claim(self.call(self.PATH))
        self.assertFalse(self.run_conditions(self.wrap(self.record(body=reference)))
                         .functions["copy"].can_omit_statement)
        incomplete = self.claim(self.call(self.PATH + " extra"))
        self.assertFalse(self.run_conditions(self.record(body=incomplete)).functions["copy"].can_omit_statement)

    def test_only_function_level_termination_fields_affect_preference(self):
        text = self.record().replace(":returns None", ':returns (Some (Expr ":decrease (fake)" '
                                     '(Nested :decrease ((expr)))))')
        self.assertTrue(self.run_conditions(self.wrap(text)).functions["copy"].omission_preferred)
        fields = ":decrease () :decrease_when None :decrease_by None"
        for tail in ("", ":decrease ((measure)) :decrease_when None :decrease_by None",
                     ":decrease () :decrease_when (Some Expr) :decrease_by None",
                     ":decrease () :decrease_when None :decrease_by (Some Proof)"):
            with self.subTest(tail=tail):
                fn = self.run_conditions(self.wrap(text.replace(fields, tail))).functions["copy"]
                self.assertTrue(fn.can_omit_statement)
                self.assertFalse(fn.omission_preferred)

    def test_missing_dynamic_or_malformed_target_cannot_borrow_a_later_path(self):
        inner = self.claim(self.call(self.RULE))
        for expression in (
            self.call(self.RULE, kind="Dynamic", args=inner),
            self.call(self.RULE + " extra", args=inner),
            self.call("sample::::keep"),
            self.call("sample::"),
            self.call(f'"{self.RULE}"'),
            self.call("elsewhere::keep"),
        ):
            with self.subTest(expression=expression):
                log = self.record(self.claim(expression), inner).replace("(Fun", "(\n Fun")
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(log)
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_result_equality_uses_one_direct_typed_call(self):
        result = self.claim(f"(> Var {self.variable()})")
        expected = self.claim(self.call(self.RULE))
        for operands in ((result, expected), (expected, result)):
            equality = f"(> Binary (BinaryOp Eq Spec) {' '.join(operands)})"
            log = self.record(self.claim(equality), extra=self.return_parameter())
            with self.subTest(operands=operands):
                fn = self.run_conditions(self.wrap(log)).functions["copy"]
                self.assertEqual(fn.predicate, self.RULE.split("::", 1)[1].replace("t%", ""))
        alternate = self.claim(self.call("sample::other"))
        ambiguous = f"(> Binary (BinaryOp Eq Spec) {expected} {alternate})"
        with self.assertRaisesRegex(Refusal, "ambiguous claim"):
            self.run_conditions(self.record(self.claim(ambiguous)))
        conditional = self.claim(f"(> Binary (BinaryOp Or) {result} {expected})")
        with self.assertRaisesRegex(Refusal, "missing or conditional claim"):
            self.run_conditions(self.record(self.claim(f"(> Binary (BinaryOp Eq Spec) {result} {conditional})")))

    def test_result_equality_requires_the_exact_return_binding_and_type(self):
        place = self.claim(f"(Place Local {self.variable()})")
        read = self.claim(f"(> ReadPlace {place} (UnfinalizedReadKind :preliminary_kind (ReadKind Copy) :id 1))")
        expected = self.claim(self.call(self.RULE))

        def equality(left, right):
            return self.claim(f"(> Binary (BinaryOp Eq Spec) {left} {right})")

        log = self.record(equality(read, expected), extra=self.return_parameter())
        self.assertEqual(self.run_conditions(log).functions["copy"].line, 3)
        for claim, extra in (
            (equality(self.claim(f"(> Var {self.variable('input')})"), expected), self.return_parameter()),
            (equality(read.replace("RustcId 14", "RustcId 2"), expected), self.return_parameter()),
            (equality(read, expected.replace("(Typ Bool)", "(Typ Int (IntRange U8))")), self.return_parameter()),
            (equality(read, expected), ""),
        ):
            with self.subTest(claim=claim, extra=extra):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(self.record(claim, extra=extra))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_result_equality_preserves_type_arguments(self):
        correct = "(Typ Datatype (Dt Path sample::t%Item) ((Typ Bool)) ())"
        wrong = correct.replace("(Typ Bool)", "(Typ Int (IntRange U8))")
        result = self.claim(f"(> Var {self.variable()})", typ=correct)
        for typ in (correct, wrong):
            expected = self.claim(self.call(self.RULE), typ=typ)
            claim = self.claim(f"(> Binary (BinaryOp Eq Spec) {result} {expected})")
            log = self.record(claim, extra=self.return_parameter(correct))
            with self.subTest(typ=typ):
                if typ == correct:
                    self.assertEqual(self.run_conditions(log).functions["copy"].line, 3)
                else:
                    with self.assertRaises(Refusal) as cm:
                        self.run_conditions(log)
                    self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_claim_span_must_name_the_function_source(self):
        for file, line in (("src/rules.rs", 3), (self.SOURCE, 5)):
            with self.subTest(file=file, line=line):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(self.record(self.claim(self.call(self.RULE), file=file, line=line)))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_claim_span_must_fall_inside_the_source_attribute(self):
        expression = self.call(self.RULE)
        for line, column, end in ((3, 0, 3), (4, 6, 7), (4, 2, 7), (3, 14, 5)):
            claim = self.claim(expression, line=line, column=column, end_column=end)
            with self.subTest(claim=claim):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(self.record(claim))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_claim_span_requires_a_nonempty_range(self):
        claim = self.claim(self.call(self.RULE), column=5, end_column=5)
        for malformed in (claim, claim.replace(": 3:5 (#0)", "")):
            with self.subTest(claim=malformed):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(self.record(malformed))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_missing_root_predicate_cannot_link_to_a_nested_spec_alias(self):
        claim = self.claim(self.call("sample::keep"))
        with self.assertRaises(Refusal) as cm:
            self.run_conditions(self.record(claim) + self.definition(self.RULE))
        self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_foreign_specification_body_is_not_indexed(self):
        mismatched = self.definition(self.RULE).replace('@@ "src/rules.rs:', '@@ "src/lib.rs:')
        self.assertEqual(self.run_conditions(self.record() + "\n" + mismatched).specs, {})

    def test_same_leaf_specs_remain_distinct_and_duplicate_identity_refuses(self):
        alternative = "sample::t%other::keep"
        text = self.record() + "\n" + self.definition(self.RULE) + "\n" + self.definition(alternative, 10)
        result = self.run_conditions(self.wrap(text))
        self.assertEqual(set(result.specs), {"a_long_module_name_for_the_printer::keep", "other::keep"})
        self.assertEqual(result.functions["copy"].predicate, "a_long_module_name_for_the_printer::keep")
        with self.assertRaisesRegex(Refusal, "ambiguous specification"):
            self.run_conditions(text + "\n" + self.definition(self.RULE, 11))

    def test_wrapped_typed_receiver_selects_only_one_shared_span(self):
        args = (':params ((@ "src/lib.rs:6:12: 6:16 (#2)" (Param :name (VarIdent "self" '
                '(VarIdentDisambiguate RustcId 2)) :typ (Typ Datatype (Dt Path sample::t%right::t%Item) () ())))) '
                ':outer_ret None')

        def functions():
            return {f"{side}::Item::copy": Function("lib.rs", 6, 6, 6, "", receiver=f"{side}::Item")
                    for side in ("left", "right")}

        text = self.wrap(self.record(path="sample::impl&%2::copy", extra=args))
        result = self.run_conditions(text, functions())
        self.assertEqual(result.functions["right::Item::copy"].statement_span, self.span)
        self.assertEqual(result.functions["left::Item::copy"].statement, "")
        with self.assertRaisesRegex(Refusal, "ambiguous Verus function"):
            self.run_conditions(text.replace("t%right", "t%absent"), functions())
        with self.assertRaisesRegex(Refusal, "duplicate Verus function"):
            self.run_conditions(text + "\n" + text, functions())

    def test_nested_closures_use_their_own_claims_and_spans(self):
        rejected = self.claim(self.call(self.RULE, kind="Dynamic"), line=8)
        accepted = self.claim(self.call("sample::nested"), line=13)
        first = self.closure(9, 11, f"({rejected})", key=":ensures")
        second = self.closure(14, 16, f"(tuple ({accepted}) ())", key=":ensure")
        log = self.record(body=f"({first} {second})")
        self.assertEqual(self.run_conditions(self.wrap(log)).functions["copy"].nested, {"nested": (13, 14, 16)})
        alternate = self.claim(self.call("sample::nested"), line=17)
        repeated_rule = self.closure(18, 20, f"(tuple ({alternate}) ())")
        duplicate = self.record(body=f"({first} {second} {repeated_rule})")
        with self.assertRaisesRegex(Refusal, "ambiguous compiled closure"):
            self.run_conditions(duplicate)

    def test_nested_closure_must_have_one_postcondition_field(self):
        first = self.claim(self.call("sample::first"), line=8)
        second = self.claim(self.call("sample::second"), line=8)
        closure = self.closure(9, 11, f"({first}) :ensure ({second})")
        with self.assertRaises(Refusal) as cm:
            self.run_conditions(self.record(body=closure))
        self.assertEqual(cm.exception.code, "PROOF-NEG-SPAN")

    def test_each_closure_reads_only_its_own_fields_with_a_nested_body(self):
        outer = self.claim(self.call("sample::outer"), line=8)
        inner = self.claim(self.call("sample::inner"), line=10)
        nested_body = self.closure(11, 13, f"({inner})", key=":ensures")
        closure = self.closure(9, 15, f"({outer})", body=nested_body)
        fn = self.run_conditions(self.wrap(self.record(body=closure))).functions["copy"]
        self.assertEqual(fn.nested, {"outer": (8, 9, 15), "inner": (10, 11, 13)})

    def test_nested_equality_needs_a_local_operand(self):
        result = self.claim(f"(> Var {self.variable()})", line=8)
        dynamic = self.claim(self.call("elsewhere::value", kind="Dynamic"), line=8)
        expected = self.claim(self.call("sample::nested"), line=8)
        for operand, claims in ((result, {"nested": (8, 9, 11)}), (dynamic, {})):
            equality = self.claim(f"(> Binary (BinaryOp Eq Spec) {operand} {expected})", line=8)
            log = self.record(body=self.closure(9, 11, f"({equality})",
                                                returns=f"(-> {self.variable()} (Typ Bool))"))
            with self.subTest(operand=operand):
                fn = self.run_conditions(log).functions["copy"]
                self.assertEqual(fn.nested, claims)

    def test_nested_equality_uses_its_own_typed_return_binding(self):
        typ = "(Typ Datatype (Dt Path sample::t%Value) ((Typ Bool)) ())"
        other_type = typ.replace("(Typ Bool)", "(Typ Int (IntRange U 8))")
        returned = self.variable()
        argument = self.variable("input", 7)

        def read(binding):
            place = self.claim(f"(Place Local {binding})", line=8, typ=typ)
            return self.claim(f"(> ReadPlace {place} (ReadKind Spec))", line=8, typ=typ)

        expected = self.claim(self.call("sample::nested"), line=8, typ=typ)
        result = read(returned)
        returns = f"(-> {returned} {typ})"
        for left, right, ret, claims in (
            (result, expected, returns, {"nested": (8, 9, 11)}),
            (expected, result, returns, {"nested": (8, 9, 11)}),
            (read(argument), expected, returns, {}),
            (read(self.variable(binder=19)), expected, returns, {}),
            (result, expected, f"(-> {returned} {other_type})", {}),
            (result, expected.replace(typ, other_type), returns, {}),
            (result, expected, "None", {}),
            (result, expected, f"(Param :name {returned} :typ {typ})", {}),
        ):
            with self.subTest(left=left, right=right, ret=ret):
                claim = self.claim(f"(> Binary (BinaryOp Eq Spec) {left} {right})", line=8)
                body = self.closure(9, 11, f"({claim})", returns=ret, params=f"(-> {argument} {typ})",
                                    param_types=typ, typ=typ)
                self.assertEqual(self.run_conditions(self.wrap(self.record(body=body))).functions["copy"].nested,
                                 claims)

    def test_nested_control_uses_complete_in_file_coordinates(self):
        claim = self.claim(self.call("sample::nested"), line=8)
        body = self.closure(9, 11, f"({claim})")
        for malformed in (
            body.replace(": 8:14 (#0)", ""),
            body.replace(": 8:14 (#0)", ": 8:5 (#0)"),
            body.replace(": 8:14 (#0)", ": 8:99 (#0)"),
            body.replace(": 8:14 (#0)", ": 7:14 (#0)"),
            body.replace(": 11:4 (#0)", ": 99:4 (#0)"),
            body.replace(": 11:4 (#0)", ": 9:2 (#0)"),
        ):
            with self.subTest(closure=malformed):
                self.assertEqual(self.run_conditions(self.record(body=malformed)).functions["copy"].nested, {})

    def test_nested_controls_reject_distinct_closures_on_the_same_lines(self):
        claim = self.claim(self.call("sample::nested"), line=8)
        first = self.closure(9, 11, f"({claim})")
        second = first.replace(":9:3:", ":9:5:").replace(":11:4 ", ":11:7 ")
        with self.assertRaisesRegex(Refusal, "ambiguous compiled closure"):
            self.run_conditions(self.record(body=f"({first} {second})"))

    def test_source_statement_refusals_survive_wrapping(self):
        for phrase in ("false", "true", "/* proof */ value", "value // comment"):
            self.annotations.statements[3] = (ATTRIBUTE.replace("value + 1", phrase), self.span)
            with self.subTest(phrase=phrase):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(self.record().replace("(Fun", "(\n Fun"))
                self.assertEqual(cm.exception.code, "PROOF-CLAIM")

    def test_malformed_declaration_and_truncated_output_refuse(self):
        for text in (self.record(path="sample::::copy"), self.record(path=self.PATH + " extra"), self.record()[:-1]):
            with self.subTest(text=text):
                with self.assertRaises(Refusal) as cm:
                    self.run_conditions(text)
                self.assertEqual(cm.exception.code, "INV-COMPILER")
