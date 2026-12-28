"""Exercise proof result joins with synthetic compiler and Verus identities."""

from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from audit import CLAIM, audit, result_names, success_names
from generate import confirmed
from inventory import Function, Inventory
import proof_engine
from refusals import Refusal


METHOD = "text::Window::is_visible"
VERUS_METHOD = "text::Window::<'_>::is_visible"
CLIENT = "check_visibility"


def result(*passed, failed=()):
    records = [{"def-path": path, "mode:": "exec", "success": success}
               for success, paths in ((True, passed), (False, failed)) for path in paths]
    return {"times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": records}]}},
            "verification-results": {"success": not failed, "errors": len(failed),
                                     "is-verifying-entire-crate": True}}


def inventory(*names, receiver="text::Window"):
    return Inventory({name: Function("lib.rs", 2, 4, 2, "", receiver=receiver) for name in names})


class ProofResultIdentityTests(unittest.TestCase):
    def test_lifetime_method_matches_its_inventory_name(self):
        for spelling in (VERUS_METHOD, "text::Window::<'input>::is_visible",
                         "text::Window::<'input, 'view>::is_visible"):
            with self.subTest(spelling=spelling):
                self.assertEqual(success_names(result(spelling), inventory(METHOD)), {METHOD})
        named = "text::Window<'view>::is_visible"
        self.assertEqual(success_names(result(VERUS_METHOD), inventory(named)), {named})
        self.assertEqual(success_names(result(METHOD), inventory(named)), {named})

    def test_lifetime_alias_requires_unique_inventory_and_verus_owners(self):
        named = "text::Window<'view>::is_visible"
        ambiguous = inventory(METHOD, named)
        self.assertEqual(success_names(result(VERUS_METHOD), ambiguous), {VERUS_METHOD})
        self.assertEqual(success_names(result(named), ambiguous), {named})

        second = "text::Window::<'input>::is_visible"
        self.assertEqual(success_names(result(VERUS_METHOD, second), inventory(METHOD)), {VERUS_METHOD, second})
        for reported in (METHOD, "text::<impl text::Window>::is_visible"):
            with self.subTest(reported=reported):
                self.assertEqual(result_names(result(reported, failed=(VERUS_METHOD,)), inventory(METHOD),
                                              success=False), {VERUS_METHOD})

    def test_lifetime_alias_requires_a_compiler_receiver(self):
        for receiver in ("", "other::Window", "text::Screen"):
            with self.subTest(receiver=receiver):
                self.assertEqual(success_names(result(VERUS_METHOD), inventory(METHOD, receiver=receiver)),
                                 {VERUS_METHOD})

    def test_lifetime_alias_preserves_module_owner_and_type_arguments(self):
        typed_methods = ("text::Window<'view, u8>::is_visible", "text::Window<'view, u16>::is_visible")
        known = inventory(METHOD, *typed_methods)
        self.assertEqual(success_names(result(*typed_methods), known), set(typed_methods))
        for spelling in ("other::Window::<'_>::is_visible", "text::Screen::<'_>::is_visible",
                         "Window::<'_>::is_visible", "text::Window::<'_>::other",
                         "text::Window::<'_, T>::is_visible", "text::Window::<u8>::is_visible",
                         "text::Window::<Key>::is_visible", "text::Window::<'_, 4>::is_visible",
                         "text::Window::<'_>::is_visible::<Key>", "<text::Window<'_> as Read>::is_visible"):
            with self.subTest(spelling=spelling):
                self.assertEqual(success_names(result(spelling), known), {spelling})
                self.assertEqual(result_names(result(failed=(spelling,)), known, success=False), {spelling})
        self.assertEqual(success_names(result(VERUS_METHOD)), {VERUS_METHOD})

    def test_exact_type_arguments_keep_their_identity(self):
        typed = "text::Window::<T>::is_visible"
        known = inventory(METHOD, typed)
        self.assertEqual(success_names(result(METHOD, typed), known), {METHOD, typed})
        self.assertEqual(result_names(result(METHOD, failed=(typed,)), known, success=False), {typed})

    def proof_fixture(self):
        root = Path(self.enterContext(TemporaryDirectory()))
        crate = root / "crate"
        source = crate / "src/lib.rs"
        source.parent.mkdir(parents=True)
        source.write_text("", encoding="utf-8")
        client = crate / "formal/client/client.rs"
        client.parent.mkdir(parents=True)
        client.write_text("", encoding="utf-8")
        target = SimpleNamespace(name="text", kind="lib", root="src/lib.rs", edition="2024",
                                 args=[], compiler_args=[], env={})
        fn = Function("lib.rs", 2, 4, 2, "", proof_name=METHOD, target=target,
                      statement="ensures visible(result)", predicate="visible", receiver="text::Window")
        row = {"function": METHOD, "file": "lib.rs", "status": CLAIM, "predicate": "visible",
               "client": CLIENT, "control": "visibility", "boundary": "visibility",
               "kind": "deciding", "decision": "Check visibility.", "reason": "Require the visibility rule."}
        claim = SimpleNamespace(client=CLIENT, scope="function")
        return crate, root / "work", target, Inventory({METHOD: fn}), row, claim

    def test_whole_crate_and_linked_client_match_the_same_method(self):
        crate, work, target, known, row, claim = self.proof_fixture()
        receipts = (result(VERUS_METHOD), result(CLIENT), result(VERUS_METHOD, f"client::{CLIENT}"))
        with (patch.object(proof_engine, "run", side_effect=receipts) as run,
              patch.object(proof_engine, "audit_controls")):
            proof_engine.baseline(crate, work, target, [row], {METHOD: row}, {}, known, {"visibility": claim})
        self.assertEqual(run.call_count, 3)
        self.assertEqual(row["status"], "proved")

    def test_linked_client_needs_both_the_registered_method_and_client(self):
        for linked, code in ((result("other::Window::<'_>::is_visible", f"client::{CLIENT}"), "PROOF-MISSING"),
                             (result(VERUS_METHOD, f"other::{CLIENT}"), "PROOF-CLIENT")):
            with self.subTest(code=code):
                crate, work, target, known, row, claim = self.proof_fixture()
                with (patch.object(proof_engine, "run", side_effect=(result(VERUS_METHOD), result(CLIENT), linked)),
                      patch.object(proof_engine, "audit_controls"),
                      self.assertRaises(Refusal) as refused):
                    proof_engine.baseline(crate, work, target, [row], {METHOD: row}, {}, known, {"visibility": claim})
                self.assertEqual(refused.exception.code, code)

    def check_control_receipts(self, *receipts):
        crate, _, target, known, row, claim = self.proof_fixture()
        controls = {"visibility": [row]}
        patches = {("visibility", "body"): ("lib.rs", "body edit", {("src/lib.rs", 3)}),
                   ("visibility", "definition"): ("lib.rs", "definition edit", {("src/client.rs", 7)})}
        with patch.object(proof_engine, "run", side_effect=receipts):
            proof_engine.check_controls(crate, [target], (controls, patches, {"visibility": claim}),
                                        known, None, {id(target): target})

    def test_controls_match_the_body_method_and_the_definition_client(self):
        self.check_control_receipts(result(failed=(VERUS_METHOD,)), result(failed=(f"client::{CLIENT}",)))

    def test_controls_refuse_an_unrelated_failed_method_or_client(self):
        with self.assertRaisesRegex(Refusal, "visibility-body: expected") as refused:
            self.check_control_receipts(result(failed=("other::Window::<'_>::is_visible",)))
        self.assertEqual(refused.exception.code, "PROOF-NEG-NOT-REJECTED")
        with self.assertRaisesRegex(Refusal, "visibility-definition: expected") as refused:
            self.check_control_receipts(result(failed=(VERUS_METHOD,)), result(failed=(VERUS_METHOD,)))
        self.assertEqual(refused.exception.code, "PROOF-NEG-NOT-REJECTED")


class ExplicitImplIdentityTests(unittest.TestCase):
    free = "drawing::Brush::width"
    method = "drawing::super::tools::Brush::width"
    display = "drawing::<impl tools::Brush>::width"

    def setUp(self):
        self.free_fn = Function("lib.rs", 2, 4, 2, "", proof_name=self.free,
                                definition="DefId(0:7 ~ sample[a123]::drawing::Brush::width)",
                                statement="ensures width_rule(result)", predicate="width_rule")
        self.method_fn = Function("lib.rs", 6, 8, 6, "", receiver="tools::Brush",
                                  definition="DefId(0:9 ~ sample[a123]::drawing::{impl#2}::width)")
        self.known = Inventory({self.free: self.free_fn, self.method: self.method_fn})

    def test_method_success_cannot_prove_same_named_free_function(self):
        row = {"function": self.free, "file": "lib.rs", "status": CLAIM, "predicate": "width_rule",
               "client": "check_width", "control": "width", "boundary": "width",
               "kind": "deciding", "decision": "Check the width.", "reason": "Require the width rule."}
        other = {"function": self.method, "file": "lib.rs", "status": "unmarked",
                 **dict.fromkeys(("predicate", "client", "control", "boundary", "kind"), "")}
        for paths in ((self.display,), ()):
            with self.subTest(paths=paths):
                receipt = result(*paths)
                with self.assertRaisesRegex(Refusal, "missing successful Verus check " + self.free):
                    audit(self.known, [row, other], receipt)
                with self.assertRaisesRegex(Refusal, "missing successful Verus check " + self.free):
                    confirmed([row, other], receipt, self.known)
                self.assertEqual(row["status"], CLAIM)

    def test_swapping_success_and_failure_keeps_each_function_separate(self):
        for passed, failed, expected_pass, expected_fail in (
            (self.free, self.display, self.free, self.method),
            (self.display, self.free, self.method, self.free),
        ):
            receipt = result(passed, failed=(failed,))
            with self.subTest(failed=failed):
                self.assertEqual(result_names(receipt, self.known), {expected_pass})
                self.assertEqual(result_names(receipt, self.known, success=False), {expected_fail})

    def test_explicit_impl_needs_a_recorded_receiver_and_impl_module(self):
        for known in (None, Inventory(), Inventory({self.free: self.free_fn})):
            self.assertEqual(success_names(result(self.display), known), {self.display})

        for receiver, definition in (
            ("tools::Brush", ""),
            ("", self.method_fn.definition),
            ("other::Brush", self.method_fn.definition),
            ("tools::Brush", "DefId(0:9 ~ sample[a123]::other::{impl#2}::width)"),
            ("tools::Brush", self.free_fn.definition),
        ):
            with self.subTest(receiver=receiver, definition=definition):
                self.method_fn.receiver = receiver
                self.method_fn.definition = definition
                self.assertEqual(success_names(result(self.display), self.known), {self.display})
        self.assertEqual(success_names(result(self.free), self.known), {self.free})

    def test_full_impl_module_receiver_and_method_are_required(self):
        peer = "drawing::super::paint::Brush::width"
        peer_display = "drawing::<impl paint::Brush>::width"
        peer_fn = Function("lib.rs", 10, 12, 10, "", receiver="paint::Brush",
                           definition="DefId(0:11 ~ sample[a123]::drawing::{impl#3}::width)")
        self.known.functions[peer] = peer_fn
        self.assertEqual(result_names(result(self.display, failed=(peer_display,)), self.known),
                         {self.method})
        self.assertEqual(result_names(result(self.display, failed=(peer_display,)), self.known, success=False),
                         {peer})
        for display in ("tools::<impl tools::Brush>::width", "drawing::<impl Brush>::width",
                        "drawing::<impl outer::tools::Brush>::width",
                        "drawing::<impl tools::Brush>::height"):
            with self.subTest(display=display):
                self.assertEqual(success_names(result(display), self.known), {display})

    def test_join_keeps_the_full_nested_module_and_handles_crate_root_impls(self):
        for display, identity, receiver, scope in (
            ("book::drawing::<impl book::tools::Brush>::width",
             "book::drawing::Brush::width", "book::tools::Brush", "book::drawing::"),
            ("<impl tools::Brush>::width", "Brush::width", "tools::Brush", ""),
        ):
            with self.subTest(display=display):
                method = Function("lib.rs", 6, 8, 6, "", receiver=receiver,
                                  definition=f"DefId(0:9 ~ sample[a123]::{scope}{{impl#2}}::width)")
                known = Inventory({identity: method})
                self.assertEqual(success_names(result(display), known), {identity})
                self.assertEqual(result_names(result(failed=(display,)), known, success=False), {identity})

    def test_unqualified_receiver_cannot_supply_a_qualified_alias(self):
        known = Inventory({
            "drawing::Brush::width": Function("lib.rs", 4, 6, 4, "", receiver="Brush",
                                             definition=self.method_fn.definition),
        })
        display = "drawing::<impl Brush>::width"
        self.assertEqual(success_names(result(display), known), {display})

    def test_target_prefix_does_not_change_the_local_impl_identity(self):
        prefix = "bin::sample::"
        self.method_fn.target = SimpleNamespace(prefix=prefix)
        self.method_fn.proof_name = self.method
        known = Inventory({prefix + self.method: self.method_fn})
        self.assertEqual(success_names(result(self.display), known), {self.method})

    def test_arguments_are_not_erased_from_explicit_impl_displays(self):
        for display in ("drawing::<impl tools::Brush<'_>>::width", "drawing::<impl tools::Brush<T>>::width",
                        "drawing::<impl tools::Brush<3>>::width", "drawing::<impl tools::Brush>::width::<T>",
                        "drawing::<impl tools::Brush::<T>>::width"):
            with self.subTest(display=display):
                self.assertEqual(success_names(result(display), self.known), {display})
                self.assertEqual(result_names(result(failed=(display,)), self.known, success=False), {display})
        for typed in ("drawing::super::tools::Brush<u8>::width",
                      "<drawing::super::tools::Brush as Measure>::width"):
            with self.subTest(typed=typed):
                self.method_fn.proof_name = typed
                known = Inventory({typed: self.method_fn})
                self.assertEqual(success_names(result(typed), known), {typed})
                self.assertEqual(success_names(result(self.display), known), {self.display})
        qualified = "drawing::<impl tools::Brush<u8>>::width"
        self.method_fn.proof_name = qualified
        self.assertEqual(success_names(result(qualified), known), {qualified})

    def test_competing_impl_or_result_records_block_the_alias(self):
        peer = "drawing::super::tools::Brush<u16>::width"
        peer_fn = Function("lib.rs", 10, 12, 10, "", receiver="tools::Brush",
                           definition="DefId(0:11 ~ sample[a123]::drawing::{impl#3}::width)")
        ambiguous = Inventory({**self.known.functions, peer: peer_fn})
        self.assertEqual(success_names(result(self.display), ambiguous), {self.display})
        self.assertEqual(success_names(result(self.method), ambiguous), {self.method})
        peer_fn.receiver = ""
        self.assertEqual(success_names(result(self.display), ambiguous), {self.display})
        peer_fn.receiver = "tools::Brush"
        peer_fn.definition = ""
        self.assertEqual(success_names(result(self.display), ambiguous), {self.display})

        for other in (self.method, self.display):
            with self.subTest(other=other):
                receipt = result(other, failed=(self.display,))
                self.assertEqual(result_names(receipt, self.known, success=False), {self.display})
        for specialized in ("drawing::<impl tools::Brush<Vec<u8>>>::width",
                            "drawing::<impl tools::Brush>::width::<u8>"):
            with self.subTest(specialized=specialized):
                receipt = result(specialized, failed=(self.display,))
                self.assertEqual(result_names(receipt, self.known, success=False), {self.display})
        receipt = result(self.method, self.display)
        receipt["times-ms"]["smt"]["smt-run-module-times"][0]["function-breakdown"][0]["mode:"] = "proof"
        self.assertEqual(success_names(receipt, self.known), {self.display})

    def test_another_row_cannot_share_the_fallback_proof_name(self):
        self.free_fn.proof_name = self.method
        self.assertEqual(success_names(result(self.display), self.known), {self.display})
        self.assertEqual(result_names(result(failed=(self.display,)), self.known, success=False), {self.display})

    def test_swapped_inventory_proof_names_do_not_supply_an_alias(self):
        self.method_fn.proof_name = self.free
        self.free_fn.proof_name = self.method
        # A non-exact receipt may only use the inventory method's name.
        self.assertEqual(success_names(result(self.display), self.known), {self.display})
