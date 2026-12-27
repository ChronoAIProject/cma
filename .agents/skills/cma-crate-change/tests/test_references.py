"""Regression tests for F2 shared-API usage probing (lib/references.py)."""

from collections import defaultdict
from contextlib import chdir, redirect_stdout
import io
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from reference_compiler import tag
import references


def make_doc(crate_name, items, paths=None, root_items=None):
    """Build a minimal rustdoc JSON 61 document for unit tests."""
    root_children = root_items if root_items is not None else list(items.keys())
    index = {
        "0": {
            "id": 0,
            "name": crate_name,
            "span": None,
            "attrs": [],
            "deprecation": None,
            "inner": {"module": {"items": root_children}},
        }
    }
    for item_id, body in items.items():
        row = dict(body)
        row.setdefault("id", item_id)
        row.setdefault("span", None)
        row.setdefault("attrs", [])
        row.setdefault("deprecation", None)
        index[str(item_id)] = row
    return {
        "root": 0,
        "format_version": 61,
        "includes_private": False,
        "index": index,
        "paths": paths or {},
    }


def artifact_row(pkg_id, target_name="lib", kind=("lib",), features=(), test_profile=False,
                 src_path=None, manifest_path=None, filenames=()):
    target = {"name": target_name, "kind": list(kind)}
    if src_path:
        target["src_path"] = str(src_path)
    row = {
        "reason": "compiler-artifact",
        "package_id": pkg_id,
        "target": target,
        "features": list(features),
        "profile": {"test": test_profile},
        "filenames": list(map(str, filenames)),
    }
    if manifest_path:
        row["manifest_path"] = str(manifest_path)
    return json.dumps(row)


def dep_msg_row(pkg_id, text, *, spans=None, target_name="lib", kind=("lib",),
                src_path=None, manifest_path=None, test_profile=False):
    target = {"name": target_name, "kind": list(kind)}
    if src_path:
        target["src_path"] = str(src_path)
    row = {
        "reason": "compiler-message",
        "package_id": pkg_id,
        "target": target,
        "profile": {"test": test_profile},
        "message": {
            "level": "warning",
            "rendered": text,
            "code": {"code": "deprecated"},
            "message": text,
            "spans": spans if spans is not None else [
                {"is_primary": True, "file_name": "src/lib.rs", "byte_start": 0, "byte_end": 1, "expansion": None}
            ],
        },
    }
    if manifest_path:
        row["manifest_path"] = str(manifest_path)
    return json.dumps(row)


def finished_row(success=True):
    return json.dumps({"reason": "build-finished", "success": success})


def tok(kind, text, start, end=None):
    end = start + len(text) if end is None else end
    return {"kind": kind, "type": "Token", "start": [start, 0, start], "end": [end, 0, end], "text": text}


def node(kind, children, start=None, end=None):
    s = start if start is not None else (children[0]["start"][0] if children else 0)
    e = end if end is not None else (children[-1]["end"][0] if children else s)
    return {"kind": kind, "type": "Node", "start": [s, 0, s], "end": [e, 0, e], "children": children}


class GenericNormalizationTests(unittest.TestCase):
    def test_nested_generic_turbofish_impl_fn_arrow_and_ufcs(self):
        paths = {
            "signing_keys::Cache::new": {"signing_keys::Cache::new"},
            "Boxed::nested_spec": {"Boxed::nested_spec"},
            "Map::insert": {"Map::insert"},
            "FnBox::call": {"FnBox::call"},
            "Work::run": {"Work::run"},
        }
        cases = [
            ("cma_service_auth::signing_keys::Cache::<KeySet, Err>::new", "signing_keys::Cache::new"),
            ("cma_service_auth::signing_keys::Cache::<Arc<KeySet>, Err>::new", "signing_keys::Cache::new"),
            ("sh::Boxed::<std::sync::Arc<T>, std::vec::Vec<std::option::Option<u8>>>::nested_spec", "Boxed::nested_spec"),
            ("cma_service_auth::signing_keys::<impl Cache<KeySet, Err>>::new", "signing_keys::Cache::new"),
            ("cma_service_auth::signing_keys::<impl Cache<Arc<KeySet>, Err>>::new", "signing_keys::Cache::new"),
            ("cma_service_auth::<impl cma_service_auth::signing_keys::Cache<KeySet, Err>>::new", "signing_keys::Cache::new"),
            ("shared::<impl Map<Vec<Option<u8>>, Result<String, ()>>>::insert", "Map::insert"),
            ("shared::FnBox::<Box<dyn Fn(u8) -> Result<Option<u8>, ()>>>::call", "FnBox::call"),
            ("<Boxed<Arc<u8>> as sh::Work<Vec<Option<u8>>>>::run", "Work::run"),
        ]
        for spelling, expected in cases:
            with self.subTest(spelling=spelling):
                self.assertEqual(references.resolve(paths, spelling), expected)

    def test_unbalanced_generics_remain_unresolved(self):
        paths = {"Cache::new": {"Cache::new"}}
        self.assertEqual(
            references.resolve_detail(paths, "shared::Cache::<Arc<KeySet>::new"),
            ("unresolved", None),
        )


class AliasAndReexportTests(unittest.TestCase):
    def test_local_renamed_reexport_and_defining_path(self):
        doc = make_doc(
            "shared",
            {
                1: {"name": "sub", "inner": {"module": {"items": [2]}}},
                2: {"name": None, "inner": {"use": {"name": "sub_alias", "id": 10, "source": "crate::inner::orig", "is_glob": False}}},
                10: {"name": "orig", "inner": {"function": {}}},
                3: {"name": None, "inner": {"use": {"name": "PublicSecret", "id": 20, "source": "priv_mod::Secret", "is_glob": False}}},
                20: {"name": "Secret", "inner": {"struct": {"kind": {"plain": {"fields": [21]}}, "impls": [22]}}},
                21: {"name": "val", "inner": {"struct_field": {}}},
                22: {"name": None, "inner": {"impl": {"trait": None, "items": [23]}}},
                23: {"name": "read", "inner": {"function": {}}},
            },
            paths={
                "10": {"crate_id": 0, "path": ["shared", "inner", "orig"], "kind": "function"},
                "20": {"crate_id": 0, "path": ["shared", "priv_mod", "Secret"], "kind": "struct"},
            },
            root_items=[1, 3],
        )
        cat = references.crate_catalog(doc)
        self.assertEqual(references.resolve(cat["paths"], "shared::sub::orig"), "sub::sub_alias")
        self.assertEqual(references.resolve(cat["paths"], "shared::inner::orig"), "sub::sub_alias")
        self.assertEqual(references.resolve(cat["paths"], "shared::priv_mod::Secret::val"), "PublicSecret::val")
        self.assertEqual(references.resolve(cat["paths"], "shared::priv_mod::Secret::read"), "PublicSecret::read")

    def test_conflicting_public_aliases_surface_ambiguity_and_disambiguate_with_span(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": None, "inner": {"use": {"name": "alias_one", "id": 10, "source": "priv::same", "is_glob": False}}},
                2: {"name": None, "inner": {"use": {"name": "alias_two", "id": 10, "source": "priv::same", "is_glob": False}}},
                10: {"name": "same", "inner": {"function": {}}},
            },
            paths={"10": {"crate_id": 0, "path": ["sh", "priv", "same"], "kind": "function"}},
            root_items=[1, 2],
        )
        cat = references.crate_catalog(doc)
        self.assertEqual(
            references.resolve_detail(cat["paths"], "sh::same"),
            ("ambiguous", ("alias_one", "alias_two")),
        )

        # Without readable source evidence, ambiguity must be surfaced for review.
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1"),
            artifact_row("eg#1"),
            dep_msg_row("am#1", "use of deprecated function `sh::same`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated function `sh::same`: cma-boundary-use sh"),
            finished_row(),
        ]
        buf = io.StringIO()
        with redirect_stdout(buf):
            problems = references.observations(rows, callers, {"sh": cat}, root=Path("/nonexistent"))
        self.assertIn("F2 review ambiguous reference sh via sh::same: matches alias_one, alias_two", problems)
        self.assertIn("F2 unobserved sh::alias_one [callable]: function has no observed production callers, remove or make private", problems)
        self.assertIn("F2 unobserved sh::alias_two [callable]: function has no observed production callers, remove or make private", problems)

        # With exact written span evidence naming only alias_one, alias_one passes and alias_two stays refused.
        with TemporaryDirectory() as td:
            root = Path(td)
            (root / "am.rs").write_text("fn a() { sh::alias_one(); }\n", encoding="utf-8")
            (root / "eg.rs").write_text("fn e() { sh::alias_one(); }\n", encoding="utf-8")
            am_start = "fn a() { sh::".__len__()
            eg_start = "fn e() { sh::".__len__()
            rows_ev = [
                artifact_row("am#1"),
                artifact_row("eg#1"),
                dep_msg_row(
                    "am#1", "use of deprecated function `sh::same`: cma-boundary-use sh",
                    spans=[{"is_primary": True, "file_name": "am.rs", "byte_start": am_start,
                            "byte_end": am_start + len("alias_one"), "expansion": None}],
                ),
                dep_msg_row(
                    "eg#1", "use of deprecated function `sh::same`: cma-boundary-use sh",
                    spans=[{"is_primary": True, "file_name": "eg.rs", "byte_start": eg_start,
                            "byte_end": eg_start + len("alias_one"), "expansion": None}],
                ),
                finished_row(),
            ]
            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                probs2 = references.observations(rows_ev, callers, {"sh": cat}, root=root)
        self.assertIn("F2 use sh::alias_one agent-manager event-gateway", buf2.getvalue())
        self.assertEqual(
            probs2,
            ["F2 unobserved sh::alias_two [callable]: function has no observed production callers, remove or make private"],
        )

    def test_private_target_members_do_not_credit_type_aliases(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "LocalAlias", "inner": {"type_alias": {"type": {"resolved_path": {"path": "inner::Hidden", "id": 10}}}}},
                2: {"name": "OtherAlias", "inner": {"type_alias": {"type": {"resolved_path": {"path": "inner::Hidden", "id": 10}}}}},
                3: {"name": "field", "inner": {"function": {}}},
            },
            paths={"10": {"crate_id": 0, "path": ["sh", "inner", "Hidden"], "kind": "struct"}},
        )
        paths = references.public_paths(doc)
        self.assertEqual(references.resolve_detail(paths, "sh::LocalAlias"), ("resolved", "LocalAlias"))
        self.assertEqual(references.resolve_detail(paths, "sh::inner::Hidden::field"), ("unresolved", None))

    def test_cross_crate_reexport_evidence_attribution_and_no_unearned_credit(self):
        base_doc = make_doc(
            "shared_base",
            {
                1: {"name": "base_shared", "inner": {"function": {}}},
                2: {"name": "base_one_side", "inner": {"function": {}}},
                3: {"name": "base_direct", "inner": {"function": {}}},
            },
        )
        kit_doc = make_doc(
            "shared_kit",
            {
                1: {"name": "reexp", "inner": {"module": {"items": [2, 3, 4, 5]}}},
                2: {"name": None, "inner": {"use": {"name": "base_shared", "id": 101, "source": "shared_base::base_shared", "is_glob": False}}},
                3: {"name": None, "inner": {"use": {"name": "base_one_side", "id": 102, "source": "shared_base::base_one_side", "is_glob": False}}},
                4: {"name": None, "inner": {"use": {"name": "base_alias", "id": 103, "source": "shared_base::base_direct", "is_glob": False}}},
                5: {"name": None, "inner": {"use": {"name": "Foreign", "id": 200, "source": "third_party::Foreign", "is_glob": False}}},
            },
            paths={
                "101": {"crate_id": 1, "path": ["shared_base", "base_shared"], "kind": "function"},
                "102": {"crate_id": 1, "path": ["shared_base", "base_one_side"], "kind": "function"},
                "103": {"crate_id": 1, "path": ["shared_base", "base_direct"], "kind": "function"},
                "200": {"crate_id": 2, "path": ["third_party", "Foreign"], "kind": "struct"},
            },
            root_items=[1],
        )
        catalogs = {
            "shared_base": references.crate_catalog(base_doc),
            "shared_kit": references.crate_catalog(kit_doc),
        }
        with TemporaryDirectory() as td:
            root = Path(td)
            eg_code = (
                "use my_kit::reexp::{base_shared as local};\n"
                "#[cfg(test)] use my_kit::reexp::base_alias as base_direct;\n"
                "use shared_base::*;\n"
                "fn eg() {\n"
                "    local();\n"
                "    base_direct();\n"
                "}\n"
            )
            (root / "eg.rs").write_text(eg_code, encoding="utf-8")
            am_code = "fn am() { shared_kit::reexp::base_alias(); }"
            (root / "am.rs").write_text(am_code, encoding="utf-8")
            ba_pos = am_code.index("base_alias")
            bs_pos = eg_code.index("base_shared")
            bd_pos = eg_code.rindex("base_direct")
            callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
            rows = [
                artifact_row("am#1"),
                artifact_row("eg#1"),
                # AM imports via shared_kit::reexp -> rustc prints shared_kit::reexp::* with owner shared_base
                dep_msg_row("am#1", "use of deprecated function `shared_kit::reexp::base_shared`: cma-boundary-use shared_base"),
                dep_msg_row("am#1", "use of deprecated function `shared_kit::reexp::base_one_side`: cma-boundary-use shared_base"),
                dep_msg_row(
                    "am#1", "use of deprecated function `shared_kit::reexp::base_direct`: cma-boundary-use shared_base",
                    spans=[{"is_primary": True, "file_name": "am.rs", "byte_start": ba_pos,
                            "byte_end": ba_pos + len("base_alias"), "expansion": None}],
                ),
                # An active grouped import gives credit. An inactive alias cannot borrow the direct call.
                dep_msg_row(
                    "eg#1", "use of deprecated function `shared_base::base_shared`: cma-boundary-use shared_base",
                    spans=[{"is_primary": True, "file_name": "eg.rs", "byte_start": bs_pos,
                            "byte_end": bs_pos + len("base_shared"), "expansion": None}],
                ),
                dep_msg_row(
                    "eg#1", "use of deprecated function `shared_base::base_direct`: cma-boundary-use shared_base",
                    spans=[{"is_primary": True, "file_name": "eg.rs", "byte_start": bd_pos,
                            "byte_end": bd_pos + len("base_direct"), "expansion": None}],
                ),
                finished_row(),
            ]
            buf = io.StringIO()
            with redirect_stdout(buf):
                problems = references.observations(
                    rows, callers, catalogs,
                    dep_renames={"eg#1": {"my_kit": "shared_kit"}},
                    root=root,
                )
        out = buf.getvalue()
        self.assertIn("F2 use shared_kit::reexp::base_shared agent-manager event-gateway", out)
        self.assertIn("F2 use shared_base::base_shared agent-manager event-gateway", out)
        self.assertIn("F2 use shared_base::base_direct agent-manager event-gateway", out)
        # Direct call to shared_base::base_direct must NOT credit shared_kit::reexp::base_alias.
        self.assertIn("F2 shared_kit::reexp::base_alias: only agent-manager references it, move it to that side", problems)
        # One-sided re-export must be refused on BOTH crates.
        self.assertIn("F2 shared_kit::reexp::base_one_side: only agent-manager references it, move it to that side", problems)
        self.assertIn("F2 shared_base::base_one_side: only agent-manager references it, move it to that side", problems)
        # Third-party re-export outside shared probe must be surfaced for review.
        self.assertIn(
            "F2 review shared_kit::reexp::Foreign [external-reexport]: re-exports third_party::Foreign "
            "outside shared deprecation probe (no proven production caller)",
            problems,
        )

    def test_renamed_local_root_cannot_credit_a_facade(self):
        base = make_doc("base", {1: {"name": "body", "inner": {"function": {}}}})
        facade = make_doc("facade", {
            1: {"name": "interface", "inner": {"module": {"items": [2]}}},
            2: {"name": None, "inner": {"use": {
                "name": "exported", "id": 10, "source": "base::body", "is_glob": False,
            }}},
        }, paths={"10": {"path": ["base", "body"], "kind": "function"}}, root_items=[1])
        catalogs = {"base": references.crate_catalog(base), "facade": references.crate_catalog(facade)}
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        with TemporaryDirectory() as td, redirect_stdout(io.StringIO()):
            root = Path(td)
            for prefix, expected in (
                ("", []),
                ("mod alt { pub mod interface { pub use base::body as exported; } }\n"
                 "use alt as\n    kit;\n", [
                    "F2 facade::interface::exported: only agent-manager references it, move it to that side",
                    "F2 unobserved facade::interface [structural-parent]: module has members observed only on agent-manager, move it to that side",
                ]),
            ):
                source = prefix + "fn main() { kit::interface::exported(); }"
                (root / "eg.rs").write_text(source)
                start = source.rindex("exported")
                rows = [
                    artifact_row("am#1"),
                    artifact_row("eg#1"),
                    dep_msg_row("am#1", "use of deprecated function `facade::interface::exported`: cma-boundary-use base"),
                    dep_msg_row("eg#1", "use of deprecated function `base::body`: cma-boundary-use base",
                                spans=[{"is_primary": True, "file_name": "eg.rs", "byte_start": start,
                                        "byte_end": start + len("exported"), "expansion": None}]),
                    finished_row(),
                ]
                problems = references.observations(rows, callers, catalogs, root=root,
                                                   dep_renames={"eg#1": {"kit": "facade"}})
                self.assertEqual(problems, expected)

    def test_ambiguous_item_deprecation_requires_review(self):
        doc = make_doc("sh", {
            1: {"name": None, "inner": {"use": {"name": "first", "id": 3, "source": "inner::same", "is_glob": False}}},
            2: {"name": None, "inner": {"use": {"name": "second", "id": 3, "source": "inner::same", "is_glob": False}}},
            3: {"name": "same", "inner": {"function": {}}, "deprecation": {"note": "legacy"}},
        }, root_items=[1, 2])
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1"),
            artifact_row("eg#1"),
            dep_msg_row("am#1", "use of deprecated function `sh::same`: legacy", spans=[]),
            dep_msg_row("eg#1", "use of deprecated function `sh::first`: legacy"),
            dep_msg_row("eg#1", "use of deprecated function `sh::second`: legacy"),
            finished_row(),
        ]
        with redirect_stdout(io.StringIO()):
            problems = references.observations(rows, callers, {"sh": references.crate_catalog(doc)})
        self.assertIn("F2 review ambiguous reference sh via sh::same: matches first, second", problems)
        for name in ("first", "second"):
            self.assertIn(f"F2 sh::{name}: only event-gateway references it, move it to that side", problems)

    def test_already_deprecated_shared_item_recognized_and_stdlib_ignored(self):
        doc = make_doc(
            "sh",
            {1: {"name": "legacy_fn", "deprecation": {"since": None, "note": "old"}, "inner": {"function": {}}}},
        )
        cat = references.crate_catalog(doc)
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1"),
            artifact_row("eg#1"),
            dep_msg_row("am#1", "use of deprecated function `sh::legacy_fn`: old"),
            dep_msg_row("eg#1", "use of deprecated function `sh::legacy_fn`: old"),
            dep_msg_row("am#1", "use of deprecated method `std::sync::atomic::AtomicUsize::compare_and_swap`: use compare_exchange"),
            finished_row(),
        ]
        buf = io.StringIO()
        with redirect_stdout(buf):
            problems = references.observations(rows, callers, {"sh": cat})
        self.assertEqual(problems, [])
        self.assertIn("F2 use sh::legacy_fn agent-manager event-gateway", buf.getvalue())


class MacroExpandedUseTests(unittest.TestCase):
    def test_macro_expanded_struct_variant_recovers_only_explicit_fields(self):
        # Simulate rust-analyzer TOKEN_TREE for:
        #   make_bind! body: Event::Bind { request_id: $id, extra: $ex }
        #   matches!(ev, Event::Bind { request_id, .. })
        #   wild!(Event::Bind { .. })
        #   meta!(Event::Bind { $f: 1 })
        tt_make = node("TOKEN_TREE", [
            tok("L_CURLY", "{", 0),
            tok("IDENT", "Event", 2), tok("COLON", ":", 7), tok("COLON", ":", 8), tok("IDENT", "Bind", 9),
            node("TOKEN_TREE", [
                tok("L_CURLY", "{", 14),
                tok("IDENT", "request_id", 16), tok("COLON", ":", 26), tok("DOLLAR", "$", 28), tok("IDENT", "id", 29),
                tok("COMMA", ",", 31),
                tok("IDENT", "extra", 33), tok("COLON", ":", 38), tok("DOLLAR", "$", 40), tok("IDENT", "ex", 41),
                tok("R_CURLY", "}", 44),
            ]),
            tok("R_CURLY", "}", 46),
        ])
        tt_matches = node("TOKEN_TREE", [
            tok("L_PAREN", "(", 50),
            tok("IDENT", "ev", 51), tok("COMMA", ",", 53),
            tok("IDENT", "Event", 55), tok("COLON", ":", 60), tok("COLON", ":", 61), tok("IDENT", "Bind", 62),
            node("TOKEN_TREE", [
                tok("L_CURLY", "{", 67),
                tok("IDENT", "request_id", 69), tok("COMMA", ",", 79),
                tok("DOT", ".", 81), tok("DOT", ".", 82),
                tok("R_CURLY", "}", 84),
            ]),
            tok("R_PAREN", ")", 85),
        ])
        tt_wild_and_meta = node("TOKEN_TREE", [
            tok("L_PAREN", "(", 90),
            tok("IDENT", "Event", 91), tok("COLON", ":", 96), tok("COLON", ":", 97), tok("IDENT", "Bind", 98),
            node("TOKEN_TREE", [
                tok("L_CURLY", "{", 103), tok("DOT", ".", 105), tok("DOT", ".", 106), tok("R_CURLY", "}", 108),
            ]),
            tok("COMMA", ",", 109),
            tok("IDENT", "Event", 111), tok("COLON", ":", 116), tok("COLON", ":", 117), tok("IDENT", "Bind", 118),
            node("TOKEN_TREE", [
                tok("L_CURLY", "{", 123),
                tok("DOLLAR", "$", 125), tok("IDENT", "f", 126), tok("COLON", ":", 127), tok("INT_NUMBER", "1", 129),
                tok("R_CURLY", "}", 131),
            ]),
            tok("R_PAREN", ")", 132),
        ])
        tree = node("SOURCE_FILE", [tt_make, tt_matches, tt_wild_and_meta])
        extracted = list(references.record_fields(tree))
        self.assertEqual(extracted, [
            (2, 13, {"request_id", "extra"}),
            (55, 66, {"request_id"}),
            (91, 102, set()),
            (111, 122, set()),
        ])

        doc = make_doc(
            "sh",
            {
                1: {"name": "Event", "inner": {"enum": {"variants": [2], "impls": []}}},
                2: {"name": "Bind", "inner": {"variant": {"kind": {"struct": {"fields": [3, 4]}}}}},
                3: {"name": "request_id", "inner": {"struct_field": {}}},
                4: {"name": "extra", "inner": {"struct_field": {}}},
            },
            root_items=[1],
        )
        cat = references.crate_catalog(doc)
        with TemporaryDirectory() as td:
            root = Path(td)
            (root / "macro.rs").write_text("// synthetic\n", encoding="utf-8")
            callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
            rows = [
                artifact_row("am#1"),
                artifact_row("eg#1"),
                dep_msg_row("am#1", "use of deprecated enum `sh::Event`: cma-boundary-use sh"),
                dep_msg_row("eg#1", "use of deprecated enum `sh::Event`: cma-boundary-use sh"),
                # AM uses matches!(ev, Event::Bind { request_id, .. }) with expansion != None
                dep_msg_row(
                    "am#1", "use of deprecated variant `sh::Event::Bind`: cma-boundary-use sh",
                    spans=[{"is_primary": True, "file_name": "macro.rs", "byte_start": 62, "byte_end": 66,
                            "expansion": {"macro_decl_name": "matches!", "span": {"file_name": "macro.rs", "byte_start": 50, "expansion": None}}}],
                ),
                # EG uses make_bind! macro constructor (byte_start=9 -> Event::Bind { request_id: $id, extra: $ex })
                dep_msg_row(
                    "eg#1", "use of deprecated variant `sh::Event::Bind`: cma-boundary-use sh",
                    spans=[{"is_primary": True, "file_name": "macro.rs", "byte_start": 9, "byte_end": 13,
                            "expansion": {"macro_decl_name": "make_bind!", "span": {"file_name": "macro.rs", "byte_start": 0, "expansion": None}}}],
                ),
                finished_row(),
            ]
            buf = io.StringIO()
            with patch.object(references, "syntax_tree", return_value=tree), redirect_stdout(buf):
                problems = references.observations(rows, callers, {"sh": cat}, root=root)
        # request_id is observed on both sides; extra is EG-only (never credited for AM's '..' wildcard!).
        self.assertIn("F2 use sh::Event::Bind::request_id agent-manager event-gateway", buf.getvalue())
        self.assertEqual(
            problems,
            ["F2 sh::Event::Bind::extra: only event-gateway references it, move it to that side"],
        )

    def test_cfg_fields_are_not_inferred_from_either_kind_of_record(self):
        source = b"""
            fn example() {
                let _ = matches!(wire, Wire::Part { visible: 0, #[cfg(any())] noise, .. });
                let Wire::Part { visible, #[cfg(any())] noise, .. } = wire;
            }
        """
        tree = references.syntax_tree(Path("sample.rs"), source)
        self.assertEqual([fields for _, _, fields in references.record_fields(tree)],
                         [{"visible"}, {"visible"}])

    def test_macro_site_disambiguation_ambiguity_and_silent_macro(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "macro_a", "span": {"filename": "crates/sh/src/lib.rs", "begin": [10, 1]}, "inner": {"macro": ""}},
                2: {"name": "macro_b", "span": {"filename": "crates/sh/src/lib.rs", "begin": [10, 1]}, "inner": {"macro": ""}},
                3: {"name": "silent_macro", "span": {"filename": "crates/sh/src/lib.rs", "begin": [20, 1]}, "inner": {"macro": ""}},
                4: {"name": "helper", "inner": {"function": {}}},
            },
        )
        cat = references.crate_catalog(doc)
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1"),
            artifact_row("eg#1"),
            # AM calls macro_a! with clear macro_decl_name -> disambiguates cleanly.
            dep_msg_row(
                "am#1", "use of deprecated function `sh::helper`: cma-boundary-use sh",
                spans=[{"is_primary": True, "file_name": "crates/sh/src/lib.rs", "byte_start": 0, "byte_end": 1,
                        "expansion": {"macro_decl_name": "sh::macro_a!", "def_site_span": {"file_name": "crates/sh/src/lib.rs", "line_start": 10},
                                      "span": {"file_name": "am.rs", "byte_start": 0, "expansion": None}}}],
            ),
            # EG expansion lacks matching macro_decl_name -> surfaces ambiguity rather than crediting both.
            dep_msg_row(
                "eg#1", "use of deprecated function `sh::helper`: cma-boundary-use sh",
                spans=[{"is_primary": True, "file_name": "crates/sh/src/lib.rs", "byte_start": 0, "byte_end": 1,
                        "expansion": {"macro_decl_name": "local_wrapper!", "def_site_span": {"file_name": "crates/sh/src/lib.rs", "line_start": 10},
                                      "span": {"file_name": "eg.rs", "byte_start": 0, "expansion": None}}}],
            ),
            finished_row(),
        ]
        buf = io.StringIO()
        with redirect_stdout(buf):
            problems = references.observations(rows, callers, {"sh": cat})
        self.assertIn("F2 review ambiguous macro expansion at crates/sh/src/lib.rs:10: matches sh::macro_a, sh::macro_b", problems)
        self.assertIn("F2 sh::macro_a: only agent-manager references it, move it to that side", problems)
        self.assertIn(
            "F2 unobserved sh::silent_macro [callable]: macro has no observed production diagnostic "
            "(remove if unused, or review if expansion emits no marked item)",
            problems,
        )


class ProductionTargetAndFeatureTests(unittest.TestCase):
    def _sample_packages(self, root):
        def pkg(name, side, role, targets, deps=None, features=None):
            return {
                "id": f"path+file://{root}/crates/{name}#0.1.0",
                "name": name,
                "manifest_path": str(root / f"crates/{name}/Cargo.toml"),
                "targets": targets,
                "dependencies": deps or [],
                "features": features or {},
                "metadata": {"cma": {"side": side, "role": role}},
            }

        return {
            "shared": pkg(
                "shared", "shared", "kit",
                [{"name": "shared", "kind": ["lib"], "src_path": str(root / "crates/shared/src/lib.rs")}],
                features={"default": [], "test-support": []},
            ),
            "am-lib": pkg(
                "am-lib", "agent-manager", "service",
                [{"name": "am_lib", "kind": ["lib"], "src_path": str(root / "crates/am-lib/src/lib.rs")}],
                deps=[{"name": "shared", "path": str(root / "crates/shared"), "kind": None, "optional": False,
                       "uses_default_features": True, "features": [], "target": None, "rename": None}],
                features={"test-support": []},
            ),
            "am-opt": pkg(
                "am-opt", "agent-manager", "kit",
                [{"name": "am_opt", "kind": ["lib"], "src_path": str(root / "crates/am-opt/src/lib.rs")}],
                deps=[{"name": "shared", "path": str(root / "crates/shared"), "kind": None, "optional": False,
                       "uses_default_features": True, "features": [], "target": None, "rename": None}],
            ),
            "am-bin": pkg(
                "am-bin", "agent-manager", "executable",
                [
                    {"name": "am-bin", "kind": ["bin"], "src_path": str(root / "crates/am-bin/src/main.rs")},
                    {"name": "am-probe", "kind": ["bin"], "src_path": str(root / "crates/am-bin/src/bin/probe.rs"),
                     "required-features": ["qualification-hooks"]},
                ],
                deps=[
                    {"name": "am-lib", "path": str(root / "crates/am-lib"), "kind": None, "optional": False,
                     "uses_default_features": True, "features": [], "target": None, "rename": None},
                    {"name": "am-opt", "path": str(root / "crates/am-opt"), "kind": None, "optional": True,
                     "uses_default_features": True, "features": [], "target": None, "rename": None},
                    {"name": "am-lib", "path": str(root / "crates/am-lib"), "kind": "dev", "optional": False,
                     "uses_default_features": True, "features": ["test-support"], "target": None, "rename": None},
                ],
                features={"qualification-hooks": ["dep:am-opt"]},
            ),
            "eg-core": pkg(
                "eg-core", "event-gateway", "domain",
                [{"name": "eg_core", "kind": ["lib"], "src_path": str(root / "crates/eg-core/src/lib.rs")}],
                deps=[{"name": "shared", "path": str(root / "crates/shared"), "kind": None, "optional": False,
                       "uses_default_features": True, "features": [], "target": None, "rename": None}],
                features={"default": [], "openapi": [], "test-support": []},
            ),
            "eg-bin": pkg(
                "eg-bin", "event-gateway", "executable",
                [
                    {"name": "eg-bin", "kind": ["lib"], "src_path": str(root / "crates/eg-bin/src/lib.rs")},
                    {"name": "eg-bin", "kind": ["bin"], "src_path": str(root / "crates/eg-bin/src/main.rs")},
                    {"name": "eg-media-probe", "kind": ["bin"], "src_path": str(root / "crates/eg-bin/tests/support/media_probe.rs")},
                    {"name": "eg-admission-fixture", "kind": ["bin"], "src_path": str(root / "crates/eg-bin/tests/admission_fixture/fixture.rs")},
                ],
                deps=[
                    {"name": "eg-core", "path": str(root / "crates/eg-core"), "kind": None, "optional": False,
                     "uses_default_features": True, "features": ["openapi"], "target": None, "rename": None},
                    {"name": "shared", "path": str(root / "crates/shared"), "kind": "dev", "optional": False,
                     "uses_default_features": True, "features": [], "target": None, "rename": None},
                ],
                features={"test-support": []},
            ),
        }

    def test_production_bins_and_graph_exclude_fixtures_optional_and_dev(self):
        with TemporaryDirectory() as td, chdir(td):
            root = Path(td)
            pkgs = self._sample_packages(root)
            self.assertEqual(references.production_bins(pkgs["am-bin"]), ["am-bin"])
            self.assertEqual(references.production_bins(pkgs["eg-bin"]), ["eg-bin"])

            am = references.production_graph(pkgs, "agent-manager")
            self.assertEqual(am["bins"], [("am-bin", "am-bin")])
            self.assertEqual(set(am["callers"]), {pkgs["am-bin"]["id"], pkgs["am-lib"]["id"]})
            self.assertNotIn(pkgs["am-opt"]["id"], am["callers"])
            self.assertNotIn("test-support", am["active_features"].get("am-lib", set()))

            eg = references.production_graph(pkgs, "event-gateway")
            self.assertEqual(eg["bins"], [("eg-bin", "eg-bin")])
            self.assertEqual(eg["active_features"]["eg-core"], {"default", "openapi"})
            self.assertNotIn(("bin", "eg-media-probe"), eg["allowed_targets"][pkgs["eg-bin"]["id"]])
            self.assertNotIn(("bin", "eg-admission-fixture"), eg["allowed_targets"][pkgs["eg-bin"]["id"]])

            # Confirm check() invokes cargo per side with --bin <prod> and NEVER --all-features or --bins.
            doc_path = root / "shared.json"
            doc_path.write_text(json.dumps(make_doc("shared", {1: {"name": "ok", "inner": {"function": {}}}})))
            invocations = []

            def fake_run(cmd, env, stdout, timeout):
                invocations.append(cmd)
                native = references.NATIVE_TARGETS[references.HOST][0]
                self.assertIn("--target", cmd)
                self.assertEqual(cmd[cmd.index("--target") + 1], native)
                product = Path(env["CARGO_TARGET_DIR"]) / native / "release"
                am = "am-bin" in cmd
                bin_name = "am-bin" if am else "eg-bin"
                side_pkg = pkgs[bin_name]["id"]
                lib_pkg = pkgs["am-lib" if am else "eg-core"]["id"]
                diagnostic = json.loads(
                    dep_msg_row(lib_pkg, "use of deprecated function `shared::ok`: cma-boundary-use shared")
                )
                diagnostic["message"]["cma_boundary_target"] = native
                stdout.write("\n".join([
                    artifact_row(pkgs["shared"]["id"], "shared", ("lib",), ("default",),
                                 filenames=(product / "libshared.rmeta",)),
                    artifact_row(lib_pkg, "lib", ("lib",), filenames=(product / "liblib.rmeta",)),
                    artifact_row(side_pkg, bin_name, ("bin",), filenames=(product / bin_name,)),
                    json.dumps(diagnostic),
                    finished_row(),
                ]) + "\n")

                class Res:
                    def check_returncode(self):
                        return None

                return Res()

            with patch.object(references.subprocess, "run", side_effect=fake_run), redirect_stdout(io.StringIO()):
                problems = references.check(pkgs, {"shared": doc_path}, root)
            self.assertEqual(problems, [])
            self.assertEqual(len(invocations), 2)
            for cmd in invocations:
                self.assertNotIn("--all-features", cmd)
                self.assertNotIn("--bins", cmd)
                self.assertIn("--bin", cmd)
                self.assertIn("--release", cmd)

    def test_resolver2_uses_cargo_filter_for_a_name_shared_with_an_ineligible_bin(self):
        with TemporaryDirectory() as td, chdir(td):
            root = Path(td)
            sample = self._sample_packages(root)
            am, eg, shared = (sample[name] for name in ("am-bin", "eg-bin", "shared"))
            companion = am["targets"][1]
            companion["required-features"] = ["paint/nested"]
            am["dependencies"] = [
                {"name": "excluded-macro", "rename": "paint", "kind": "build",
                 "path": str(root / "excluded-macro"), "features": ["tool"]},
            ]
            secondary = dict(am, id="am-secondary#1", name="am-secondary",
                             manifest_path=str(root / "crates/am-secondary/Cargo.toml"),
                             features={"disabled": []})
            secondary_main = dict(companion, name="am-secondary",
                                  src_path=str(root / "crates/am-secondary/src/main.rs"))
            del secondary_main["required-features"]
            secondary_probe = dict(companion, src_path=str(root / "crates/am-secondary/src/probe.rs"))
            secondary_probe["required-features"] = ["disabled"]
            secondary["targets"] = [secondary_main, secondary_probe]
            packages = {pkg["name"]: pkg for pkg in (am, secondary, eg, shared)}
            (root / "Cargo.toml").write_text('[workspace]\nresolver = "2"\n')
            doc = root / "shared.json"
            doc.write_text(json.dumps(make_doc("shared", {})))
            target = references.NATIVE_TARGETS[references.HOST][0]
            am_targets = [(am, am["targets"][0]), (am, companion), (secondary, secondary_main)]

            def run(cmd, *, env, stdout, **kwargs):
                if "--unit-graph" in cmd:
                    units = [
                        {"pkg_id": pkg["id"], "target": binary, "platform": target, "mode": "check",
                         "profile": {"name": "release"}, "features": []}
                        for pkg, binary in am_targets
                    ]
                    json.dump({"version": 1, "units": units, "roots": [0, 1, 2]}, stdout)
                else:
                    selected = [(eg, eg["targets"][1])]
                    if "am-bin" in cmd:
                        self.assertEqual(cmd[cmd.index("--message-format=json") + 1:],
                                         ["--bins", "-p", "am-bin", "-p", "am-secondary"])
                        selected = am_targets
                    release = Path(env["CARGO_TARGET_DIR"]) / target / "release"
                    for pkg, binary in selected:
                        stdout.write(artifact_row(
                            pkg["id"], binary["name"], ("bin",), [], src_path=binary["src_path"],
                            manifest_path=pkg["manifest_path"], filenames=(release / binary["name"],)))
                        stdout.write("\n")
                    stdout.write(finished_row() + "\n")
                return subprocess.CompletedProcess(cmd, 0)

            with patch.object(references.subprocess, "run", side_effect=run), redirect_stdout(io.StringIO()):
                self.assertEqual(references.check(packages, {"shared": doc}, root), [])

    def test_resolver2_compiles_the_cargo_selected_source_binary(self):
        with TemporaryDirectory() as td, chdir(td):
            root = Path(td)
            packages = self._sample_packages(root)
            am, eg, shared = (packages[name] for name in ("am-bin", "eg-bin", "shared"))
            packages = {pkg["name"]: pkg for pkg in (am, eg, shared)}
            am["features"] = {"default": []}
            am["dependencies"] = [
                {"name": "excluded-macro", "rename": "paint", "kind": "build",
                 "path": str(root / "excluded-macro"), "features": ["tool"]},
            ]
            main, companion = am["targets"]
            companion["required-features"] = ["paint/nested"]
            fixture = dict(companion, name="fixture", src_path=str(root / "crates/am-bin/tests/fixture.rs"))
            am["targets"].append(fixture)
            doc = root / "shared.json"
            doc.write_text(json.dumps(make_doc("shared", {1: {"name": "probe", "inner": {"function": {}}}})))
            target = references.NATIVE_TARGETS[references.HOST][0]
            invocations = []

            def run(cmd, *, env, stdout, **kwargs):
                invocations.append(cmd)
                is_am = "am-bin" in cmd
                if "--unit-graph" in cmd:
                    self.assertEqual(cmd[-6:], ["-Z", "unstable-options", "--unit-graph", "--bins", "-p", "am-bin"])
                    units = [
                        {"pkg_id": am["id"], "target": binary, "platform": target, "mode": "check",
                         "profile": {"name": "release"}, "features": ["default"]}
                        for binary in (main, companion, fixture)
                    ]
                    json.dump({"version": 1, "units": units, "roots": [2, 1, 0]}, stdout)
                    return

                pkg = am if is_am else eg
                release = Path(env["CARGO_TARGET_DIR"]) / target / "release"
                rows = []
                for binary in pkg["targets"]:
                    if binary["name"] not in cmd or binary["kind"] != ["bin"]:
                        continue
                    name, source = binary["name"], binary["src_path"]
                    if is_am and binary == companion and artifact_change == "source":
                        source = str(Path(source).with_name("different.rs"))
                    features = ["default"] if is_am else []
                    if is_am and binary == companion and artifact_change == "features":
                        features = []
                    rows.append(artifact_row(pkg["id"], name, ("bin",), features,
                                             src_path=source, manifest_path=pkg["manifest_path"],
                                             filenames=(release / name,)))
                    if not is_am or (binary == companion and native_call):
                        use = json.loads(dep_msg_row(pkg["id"], "use of deprecated function `shared::probe`: "
                                                    "cma-boundary-use shared", target_name=name, kind=("bin",),
                                                    src_path=source, manifest_path=pkg["manifest_path"]))
                        use["message"]["cma_boundary_target"] = target
                        rows.append(json.dumps(use))
                if is_am:
                    host = json.loads(dep_msg_row(am["id"], "use of deprecated function `shared::probe`: "
                                                  "cma-boundary-use shared", target_name="build-script-build",
                                                  kind=("custom-build",)))
                    host["message"]["cma_boundary_target"] = None
                    rows.append(json.dumps(host))
                stdout.write("\n".join([*rows, finished_row()]) + "\n")
                return subprocess.CompletedProcess(cmd, 0)

            one_side = ["F2 shared::probe: only event-gateway references it, move it to that side"]
            for resolver, native_call, problems in (("2", True, []), ("2", False, one_side),
                                                    ("1", True, one_side)):
                with self.subTest(resolver=resolver, native_call=native_call):
                    invocations.clear()
                    artifact_change = None
                    (root / "Cargo.toml").write_text(f'[workspace]\nresolver = "{resolver}"\n')
                    with patch.object(references.subprocess, "run", side_effect=run), redirect_stdout(io.StringIO()):
                        self.assertEqual(references.check(packages, {"shared": doc}, root), problems)
                    self.assertEqual(any("--unit-graph" in cmd for cmd in invocations), resolver == "2")
                    compile_am = next(cmd for cmd in invocations if "--message-format=json" in cmd)
                    am_bins = [value for flag, value in zip(compile_am, compile_am[1:]) if flag == "--bin"]
                    self.assertEqual(am_bins, ["am-bin", "am-probe"] if resolver == "2" else ["am-bin"])

            (root / "Cargo.toml").write_text('[workspace]\nresolver = "2"\n')
            for artifact_change in ("source", "features"):
                with self.subTest(artifact_change=artifact_change):
                    with patch.object(references.subprocess, "run", side_effect=run):
                        with self.assertRaisesRegex(references.Refusal, "binary artifact disagrees"):
                            references.check(packages, {"shared": doc}, root)

    def test_resolver2_plans_binaries_with_a_bom_in_the_manifest(self):
        with TemporaryDirectory() as td, chdir(td):
            root = Path(td)
            pkg = self._sample_packages(root)["am-bin"]
            target = references.NATIVE_TARGETS[references.HOST][0]
            (root / "Cargo.toml").write_text('[workspace]\nresolver = "2"\n', encoding="utf-8-sig")
            unit = {"pkg_id": pkg["id"], "target": pkg["targets"][0], "platform": target,
                    "mode": "check", "profile": {"name": "release"}, "features": []}

            def run(cmd, *, stdout, **kwargs):
                json.dump({"version": 1, "units": [unit], "roots": [0]}, stdout)

            with patch.object(references.subprocess, "run", side_effect=run) as cargo:
                references._cargo_bin_plan([pkg], ["cargo", "check"], target, {}, root / "plan.json")
            cargo.assert_called_once()

    def test_target_inactive_normal_edge_does_not_credit_build_use(self):
        # The build edge qualifies the companion binary on both hosts.
        # Only the Linux graph has the normal edge.
        with TemporaryDirectory() as td, chdir(td):
            root = Path(td)
            packages = self._sample_packages(root)
            am = packages["am-bin"]
            lib = packages["am-lib"]
            normal = am["dependencies"][0]
            normal.update(target='cfg(target_os = "linux")', rename="native", features=["test-support"])
            am["dependencies"].append(dict(normal, kind="build", target=None))
            am["targets"][1]["required-features"] = ["native/test-support"]
            doc = root / "shared.json"
            doc.write_text(json.dumps(make_doc("shared", {
                1: {"name": "probe", "inner": {"function": {}}},
            })))

            invocations = []
            native_call = False

            def recorded(cmd, *, stdout, **kwargs):
                invocations.append(cmd)
                message = "use of deprecated function `shared::probe`: cma-boundary-use shared"
                out = Path(kwargs["env"]["CARGO_TARGET_DIR"])
                native = "aarch64-apple-darwin"
                product = out / native / "release"

                def diagnostic(pkg, target_name, triple, kind=("lib",)):
                    row = json.loads(dep_msg_row(pkg["id"], message, target_name=target_name, kind=kind))
                    row["message"]["cma_boundary_target"] = triple
                    return json.dumps(row)

                if "am-bin" in cmd:
                    rows = [
                        diagnostic(am, "build-script-build", None, ("custom-build",)),
                        diagnostic(lib, "am_lib", None),
                        artifact_row(lib["id"], "am_lib", features=("test-support",),
                                     filenames=(out / "release/libam_lib.rlib",)),
                        artifact_row(am["id"], "am-bin", ("bin",), filenames=(product / "am-bin",)),
                    ]
                    if "am-probe" in cmd:
                        if native_call:
                            rows.append(diagnostic(am, "am-probe", native, ("bin",)))
                        rows.append(artifact_row(am["id"], "am-probe", ("bin",),
                                                 filenames=(product / "am-probe",)))
                else:
                    eg = packages["eg-core"]
                    rows = [
                        diagnostic(eg, "eg_core", native),
                        artifact_row(eg["id"], "eg_core", features=("default", "openapi"),
                                     filenames=(product / "libeg_core.rmeta",)),
                        artifact_row(packages["eg-bin"]["id"], "eg-bin", ("bin",),
                                     filenames=(product / "eg-bin",)),
                    ]
                stdout.write("\n".join([*rows, finished_row()]))
                return unittest.mock.Mock()

            with patch.object(references, "HOST", "arm64-macos"):
                graph = references.production_graph(packages, "agent-manager")
                with patch.object(references.subprocess, "run", side_effect=recorded), redirect_stdout(io.StringIO()):
                    problems = references.check(packages, {"shared": doc}, root)
                self.assertEqual(problems, [
                    "F2 shared::probe: only event-gateway references it, move it to that side",
                ])
                for cmd in invocations:
                    self.assertEqual(cmd[cmd.index("--target") + 1], "aarch64-apple-darwin")
                self.assertNotIn(lib["id"], graph["callers"])
                self.assertNotIn(lib["id"], graph["expected_features"])
                self.assertEqual(graph["dep_renames"][am["id"]], {})
                native_call = True
                with patch.object(references.subprocess, "run", side_effect=recorded), redirect_stdout(io.StringIO()):
                    self.assertEqual(references.check(packages, {"shared": doc}, root), [])
                self.assertEqual(graph["bins"], [("am-bin", "am-bin"), ("am-bin", "am-probe")])
                self.assertIn((am["id"], "am-probe"), graph["required_bins"])
                with patch.dict(os.environ, {"CARGO_BUILD_TARGET": "unverified-cross-target"}):
                    with self.assertRaisesRegex(ValueError, "requires the native Cargo target"):
                        references.check(packages, {"shared": doc}, root)

            with patch.object(references, "HOST", "x86-linux"):
                graph = references.production_graph(packages, "agent-manager")
                self.assertIn(lib["id"], graph["required_built"])
                self.assertEqual(graph["expected_features"][lib["id"]], {"test-support"})
                self.assertEqual(graph["dep_renames"][am["id"]], {"native": "am_lib"})
                self.assertIn(("am-bin", "am-probe"), graph["bins"])

    def test_inactive_target_cannot_authorize_build_only_feature(self):
        with TemporaryDirectory() as td:
            packages = self._sample_packages(Path(td))
            deps = packages["am-bin"]["dependencies"]
            deps.extend([
                dict(deps[0], target='cfg(all(unix, not(target_os = "macos")))', features=["test-support"]),
                dict(deps[0], kind="build", features=["test-support"]),
            ])
            with patch.object(references, "HOST", "arm64-macos"):
                graph = references.production_graph(packages, "agent-manager")
            lib = packages["am-lib"]["id"]
            self.assertEqual(graph["expected_features"][lib], set())
            rows = [artifact_row(lib, "am_lib", features=("test-support",)), finished_row()]
            with self.assertRaisesRegex(ValueError, "unexpected production features: test-support"):
                references._collect_stream(rows, graph["callers"], {}, {}, expected_features=graph["expected_features"])

    def test_host_artifact_features_and_warnings_do_not_contaminate_target(self):
        triple = "aarch64-apple-darwin"
        with TemporaryDirectory() as td:
            out = Path(td)
            host = out / "release/deps/libam_lib.rlib"
            target = out / triple / "release/deps/libam_lib.rmeta"
            message = "use of deprecated function `sh::probe`: cma-boundary-use sh"
            host_warning = json.loads(dep_msg_row("am#1", message, target_name="am_lib"))
            host_warning["message"]["cma_boundary_target"] = None
            target_warning = json.loads(dep_msg_row("am#1", message, target_name="am_lib"))
            target_warning["message"]["cma_boundary_target"] = triple
            callers = {"am#1": "agent-manager"}
            catalogs = references._normalize_catalogs({"sh": {"probe": {"probe"}}})
            for both, expected, features in (
                (False, set(), ()),
                (True, {"agent-manager"}, ("build-only",)),
            ):
                with self.subTest(target_calls=both):
                    rows = [
                        json.dumps(host_warning),
                        artifact_row("am#1", "am_lib", features=("build-only",), filenames=(host,)),
                        artifact_row("am#1", "am_lib", features=features, filenames=(target,)),
                        finished_row(),
                    ]
                    if both:
                        rows.insert(1, json.dumps(target_warning))
                    state = {"uses": defaultdict(set), "nonprod_uses": defaultdict(set)}
                    references._collect_stream(rows, callers, catalogs, state,
                                               native_target=triple, artifact_root=out,
                                               expected_features={"am#1": set(features)})
                    self.assertEqual(state["uses"].get("sh::probe", set()), expected)
                    self.assertEqual(state["nonprod_uses"]["sh::probe"], {"agent-manager"})
            host_warning["message"].pop("cma_boundary_target")
            rows[0] = json.dumps(host_warning)
            with self.assertRaisesRegex(ValueError, "diagnostic lacks a target unit"):
                references._collect_stream(rows, callers, catalogs, state, native_target=triple,
                                           artifact_root=out)
            with self.assertRaisesRegex(ValueError, "unexpected production features"):
                references._collect_stream(rows, callers, catalogs, state, native_target=triple,
                                           artifact_root=out, expected_features={"am#1": set()})

    def test_proc_macro_dependency_does_not_make_its_host_dependencies_callers(self):
        with TemporaryDirectory() as td:
            packages = self._sample_packages(Path(td))
            root = packages["am-bin"]
            macro = packages["am-lib"]
            kit = packages["am-opt"]
            macro["targets"][0]["kind"] = ["proc-macro"]
            macro["dependencies"].append(dict(root["dependencies"][1], optional=False))
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["required_built"], {root["id"]})
            self.assertNotIn(kit["id"], graph["expected_features"])

            root["dependencies"][1]["optional"] = False
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["required_built"], {root["id"], kit["id"]})

    def test_proc_macro_features_do_not_select_its_own_application_binary(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            packages = self._sample_packages(root)
            app = packages["am-bin"]
            macro = packages["am-lib"]
            helper = packages["am-opt"]
            macro["metadata"]["cma"]["role"] = "executable"
            macro["targets"][0]["kind"] = ["proc-macro"]
            macro["targets"].extend([
                {"name": "macro-cli", "kind": ["bin"], "src_path": str(root / "crates/am-lib/src/main.rs")},
                {"name": "macro-extra", "kind": ["bin"], "src_path": str(root / "crates/am-lib/src/extra.rs"),
                 "required-features": ["test-support"]},
            ])
            macro["features"].update({"test-support": ["dep:am-opt", "nested"], "nested": []})
            macro["dependencies"].append(dict(app["dependencies"][1]))
            app["dependencies"][0]["rename"] = "decorate"
            app["features"]["default"] = ["decorate/test-support"]
            app["targets"][1]["required-features"] = ["decorate/nested"]

            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["bins"], [
                ("am-bin", "am-bin"), ("am-bin", "am-probe"), ("am-lib", "macro-cli"),
            ])
            self.assertEqual(graph["expected_features"][macro["id"]], set())
            self.assertNotIn(helper["id"], graph["required_built"])

            macro["features"]["default"] = ["test-support"]
            graph = references.production_graph(packages, "agent-manager")
            self.assertIn(("am-lib", "macro-extra"), graph["bins"])
            self.assertEqual(graph["expected_features"][macro["id"]], {"default", "test-support", "nested"})
            self.assertIn(helper["id"], graph["required_built"])

    def test_optional_alias_feature_forwarding_matches_cargo(self):
        with TemporaryDirectory() as td, patch.object(references, "HOST", "arm64-macos"):
            packages = self._sample_packages(Path(td))
            app, macro = packages["am-bin"], packages["am-lib"]
            macro["targets"][0]["kind"] = ["proc-macro"]
            dep = app["dependencies"][0]
            dep.update(rename="paint", optional=True, target='cfg(target_os = "macos")')
            app["targets"][1]["required-features"] = ["paint"]
            app["features"].update({"default": ["paint/test-support"], "paint": ["dep:paint"]})
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["expected_features"][app["id"]], {"default", "paint"})
            self.assertIn(("am-bin", "am-probe"), graph["bins"])
            self.assertNotIn(macro["id"], graph["callers"])

            dep["target"] = 'cfg(target_os = "linux")'
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["expected_features"][app["id"]], {"default"})
            self.assertEqual(graph["bins"], [("am-bin", "am-bin")])

            dep["target"] = None
            app["features"]["default"] = ["paint?/test-support"]
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["expected_features"][app["id"]], {"default"})
            self.assertEqual(graph["bins"], [("am-bin", "am-bin")])
            app["features"].pop("paint")
            app["features"]["default"] = ["dep:paint", "paint?/test-support"]
            app["targets"][1]["required-features"] = ["paint/test-support"]
            graph = references.production_graph(packages, "agent-manager")
            self.assertEqual(graph["expected_features"][app["id"]], {"default"})
            self.assertIn(("am-bin", "am-probe"), graph["bins"])

    def test_host_features_qualify_consumer_alias_without_crediting_host_calls(self):
        with TemporaryDirectory() as td, patch.object(references, "HOST", "arm64-macos"):
            packages = self._sample_packages(Path(td))
            app, lib, helper = packages["am-bin"], packages["am-lib"], packages["am-opt"]
            dep = app["dependencies"][0]
            dep.update(rename="paint", optional=True)
            app["features"]["default"] = ["dep:paint"]
            app["targets"][1]["required-features"] = ["paint/test-support"]
            build = dict(app["dependencies"][1], kind="build", optional=False)
            app["dependencies"].append(build)
            helper["dependencies"].append(dict(dep, optional=False, features=["test-support"]))
            for kind in (["lib"], ["proc-macro"]):
                with self.subTest(kind=kind):
                    lib["targets"][0]["kind"] = kind
                    build["target"] = 'cfg(target_os = "macos")'
                    graph = references.production_graph(packages, "agent-manager")
                    self.assertIn(("am-bin", "am-probe"), graph["bins"])
                    self.assertNotIn(helper["id"], graph["required_built"])
                    self.assertEqual(graph["expected_features"].get(lib["id"]), set() if kind == ["lib"] else None)
                    build["target"] = 'cfg(target_os = "linux")'
                    graph = references.production_graph(packages, "agent-manager")
                    self.assertEqual(graph["bins"], [("am-bin", "am-bin")])

    def test_disabled_optional_normal_edge_can_leave_an_active_build_requirement(self):
        with TemporaryDirectory() as td, patch.object(references, "HOST", "arm64-macos"):
            packages = self._sample_packages(Path(td))
            app = packages["am-bin"]
            macro = packages["am-lib"]
            macro["targets"][0]["kind"] = ["proc-macro"]
            normal = app["dependencies"][0]
            normal.update(rename="paint", optional=True, uses_default_features=False)
            macro["features"].update({"tool": ["test-support"]})
            app["features"]["default"] = ["paint?/tool"]
            app["targets"][1]["required-features"] = ["paint/test-support"]
            build = dict(normal, kind="build", optional=False, features=["tool"])
            app["dependencies"].append(build)

            for edge, selected in (
                ({}, True),
                ({"target": 'cfg(target_os = "linux")'}, False),
                ({"optional": True}, False),
                ({"kind": "dev"}, False),
            ):
                with self.subTest(edge=edge):
                    app["dependencies"][-1] = dict(build, **edge)
                    graph = references.production_graph(packages, "agent-manager")
                    self.assertEqual(("am-bin", "am-probe") in graph["bins"], selected)
                    self.assertNotIn(macro["id"], graph["callers"])
                    self.assertNotIn(macro["id"], graph["expected_features"])
                    self.assertEqual(graph["dep_renames"][app["id"]], {})

    def test_compiler_tag_preserves_messages_and_identifies_host_and_target(self):
        line = b'{"$message_type":"diagnostic","message":"a warning"}\n'
        original = json.loads(line)
        for triple in (None, "aarch64-apple-darwin"):
            with self.subTest(triple=triple):
                self.assertEqual(json.loads(tag(line, triple)), dict(original, cma_boundary_target=triple))
        for passthrough in (b"plain text\n", b"{not JSON}\n", b'{"$message_type":"artifact"}\n'):
            self.assertEqual(tag(passthrough, None), passthrough)

    def test_target_selectors_on_the_pinned_hosts(self):
        with TemporaryDirectory() as td:
            packages = self._sample_packages(Path(td))
            dep = packages["am-bin"]["dependencies"][0]
            for host, target, active in (
                ("arm64-macos", "aarch64-apple-darwin", True),
                ("arm64-macos", "x86_64-unknown-linux-gnu", False),
                ("x86-linux", 'cfg(any(target_os = "linux", windows))', True),
                ("x86-linux", 'cfg(all(unix, target_arch = "aarch64"))', False),
                ("arm64-macos", 'cfg(not(any(target_os = "linux", windows)))', True),
            ):
                with self.subTest(host=host, target=target), patch.object(references, "HOST", host):
                    dep["target"] = target
                    graph = references.production_graph(packages, "agent-manager")
                    self.assertEqual(packages["am-lib"]["id"] in graph["callers"], active)
            dep["target"] = 'cfg(not(target_feature = "custom"))'
            with patch.object(references, "HOST", "arm64-macos"), self.assertRaisesRegex(
                    ValueError, "cannot evaluate Cargo target predicate"):
                references.production_graph(packages, "agent-manager")

    def test_missing_shared_rustdoc_fails_before_the_build(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            packages = self._sample_packages(root)
            with self.assertRaisesRegex(ValueError, "missing shared library rustdoc for shared"):
                references.check(packages, {}, root)

    def test_artifacts_must_include_the_selected_bin_and_no_extra_features(self):
        callers = {"am#1": "agent-manager"}
        state = {"prod_features": {}}
        rows = [artifact_row("am#1"), finished_row()]
        with self.assertRaisesRegex(ValueError, "missing production binary artifacts: am"):
            references._collect_stream(rows, callers, {}, state, required_bins={("am#1", "am")})

        rows = [artifact_row("am#1", features=("test-support",)), finished_row()]
        with self.assertRaisesRegex(ValueError, "unexpected production features: test-support"):
            references._collect_stream(rows, callers, {}, state, expected_features={"am#1": set()})

    def test_observations_never_promotes_test_or_fixture_targets(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "prod_one_side", "inner": {"function": {}}},
                2: {"name": "fixture_only", "inner": {"function": {}}},
            },
        )
        cat = references.crate_catalog(doc)
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1", "am", ("bin",), src_path="/w/crates/am/src/main.rs", manifest_path="/w/crates/am/Cargo.toml"),
            artifact_row("eg#1", "eg", ("bin",), src_path="/w/crates/eg/src/main.rs", manifest_path="/w/crates/eg/Cargo.toml"),
            # EG production calls prod_one_side; AM calls it ONLY in a test target -> MUST NOT pass!
            dep_msg_row("eg#1", "use of deprecated function `sh::prod_one_side`: cma-boundary-use sh",
                        target_name="eg", kind=("bin",), src_path="/w/crates/eg/src/main.rs", manifest_path="/w/crates/eg/Cargo.toml"),
            dep_msg_row("am#1", "use of deprecated function `sh::prod_one_side`: cma-boundary-use sh",
                        target_name="integration", kind=("test",)),
            # EG calls fixture_only ONLY inside a tests/ fixture [[bin]] -> MUST be refused as [test-only]!
            dep_msg_row("eg#1", "use of deprecated function `sh::fixture_only`: cma-boundary-use sh",
                        target_name="eg-fixture", kind=("bin",),
                        src_path="/w/crates/eg/tests/fixture.rs", manifest_path="/w/crates/eg/Cargo.toml"),
            finished_row(),
        ]
        buf = io.StringIO()
        with redirect_stdout(buf):
            problems = references.observations(rows, callers, {"sh": cat})
        self.assertIn("F2 sh::prod_one_side: only event-gateway references it, move it to that side", problems)
        self.assertIn(
            "F2 unobserved sh::fixture_only [test-only]: observed only in non-production targets/scopes "
            "(event-gateway); no production callers",
            problems,
        )

    def test_profileless_diagnostic_from_test_library_with_production_binary(self):
        # Cargo's compiler-message does not include the artifact's profile.
        message = "use of deprecated function `sh::probe`: cma-boundary-use sh"
        warning = json.loads(dep_msg_row("am#1", message, target_name="am_lib"))
        del warning["profile"]
        rows = [
            json.dumps(warning),
            artifact_row("am#1", "am_lib", test_profile=True),
            artifact_row("am#1", "am", ("bin",)),
            dep_msg_row("eg#1", message),
            artifact_row("eg#1"),
            finished_row(),
        ]
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        with redirect_stdout(io.StringIO()):
            problems = references.observations(rows, callers, {"sh": {"probe": {"probe"}}})
        self.assertEqual(problems, ["F2 sh::probe: only event-gateway references it, move it to that side"])
        rows.insert(2, artifact_row("am#1", "am_lib"))
        with self.assertRaisesRegex(ValueError, "ambiguous artifact configurations for am_lib"):
            references.observations(rows, callers, {"sh": {"probe": {"probe"}}})

    def test_same_library_with_two_feature_sets_cannot_supply_a_caller(self):
        # A build unit without the normal feature can enable cfg(not(feature = "prod")).
        # A compiler-message names only the target, so the warning cannot pick a unit.
        message = "use of deprecated function `sh::probe`: cma-boundary-use sh"
        warning = json.loads(dep_msg_row("am#1", message, target_name="am_lib"))
        del warning["profile"]
        rows = [
            json.dumps(warning),
            artifact_row("am#1", "am_lib", features=("prod",)),
            artifact_row("am#1", "am_lib"),
            dep_msg_row("eg#1", message),
            artifact_row("eg#1"),
            finished_row(),
        ]
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        with self.assertRaisesRegex(ValueError, "ambiguous artifact configurations for am_lib"):
            references.observations(rows, callers, {"sh": {"probe": {"probe"}}})
        rows[2] = rows[1]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(references.observations(rows, callers, {"sh": {"probe": {"probe"}}}), [])

    def test_cfg_evaluator_distinguishes_test_not_test_and_features(self):
        cases = [
            ("test", set(), True),
            ("not(test)", set(), False),
            ('feature = "test-support"', {"default", "openapi"}, True),
            ('feature = "openapi"', {"default", "openapi"}, False),
            ('target_os = "linux"', set(), False),
            ('not(target_os = "linux")', set(), False),
            ('all(test, target_os = "linux")', set(), True),
            ('any(test, target_os = "linux")', set(), False),
        ]
        for cfg, enabled, inactive in cases:
            with self.subTest(cfg=cfg):
                tree = references.syntax_tree(Path("sample.rs"), f"#[cfg({cfg})] fn sample() {{}}".encode())
                function, = (child for child in tree["children"] if child["kind"] == "FN")
                self.assertEqual(references._node_is_nonprod_cfg(function, enabled), inactive)

    def test_nonproduction_references_finds_tests_and_inactive_crate_without_false_matches(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            pkgs = self._sample_packages(root)
            (root / "crates/am-opt/src").mkdir(parents=True)
            (root / "crates/am-opt/src/lib.rs").write_text("pub fn q() { shared::opt_fn(); }\n", encoding="utf-8")
            (root / "crates/eg-bin/tests/support").mkdir(parents=True)
            (root / "crates/eg-bin/tests/support/media_probe.rs").write_text(
                "use shared::{Fetcher, Cache};\nstruct M; impl Fetcher for M { fn fetch(&self) {} }\n"
                "fn main() { Cache::<u8, ()>::with_fetcher(); }\n",
                encoding="utf-8",
            )
            doc = make_doc(
                "shared",
                {
                    1: {"name": "opt_fn", "inner": {"function": {}}},
                    2: {"name": "dead_fn", "inner": {"function": {}}},
                    3: {"name": "Fetcher", "inner": {"trait": {"items": [4]}}},
                    4: {"name": "fetch", "inner": {"function": {"has_body": False}}},
                    5: {"name": "Cache", "inner": {"struct": {"kind": {"plain": {"fields": []}}, "impls": [6]}}},
                    6: {"name": None, "inner": {"impl": {"trait": None, "items": [7, 8]}}},
                    7: {"name": "with_fetcher", "inner": {"function": {}}},
                    8: {"name": "dead_method", "inner": {"function": {}}},
                },
                root_items=[1, 2, 3, 5],
            )
            cat = references.crate_catalog(doc)
            am_g = references.production_graph(pkgs, "agent-manager")
            eg_g = references.production_graph(pkgs, "event-gateway")
            prod_callers = {**am_g["callers"], **eg_g["callers"]}
            prod_feats = {**am_g["active_features"], **eg_g["active_features"]}
            nonprod = references.nonproduction_references(pkgs, {"shared": cat}, prod_feats, prod_callers)
        self.assertEqual(nonprod["shared::opt_fn"], {"agent-manager"})
        self.assertEqual(nonprod["shared::Fetcher"], {"event-gateway"})
        self.assertEqual(nonprod["shared::Fetcher::fetch"], {"event-gateway"})
        self.assertEqual(nonprod["shared::Cache::with_fetcher"], {"event-gateway"})
        self.assertNotIn("shared::dead_fn", nonprod)
        self.assertNotIn("shared::Cache::dead_method", nonprod)


class ClassificationAndBoundaryContractTests(unittest.TestCase):
    def test_legitimate_two_sided_crate_passes_with_structural_and_trait_reports(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "proto", "inner": {"module": {"items": [2, 3]}}},
                2: {"name": "parse", "inner": {"function": {}}},
                3: {"name": "KeySet", "inner": {"trait": {"items": [4]}}},
                4: {"name": "contains", "inner": {"function": {"has_body": False}}},
            },
            root_items=[1],
        )
        cat = references.crate_catalog(doc)
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        with TemporaryDirectory() as td:
            root = Path(td)
            source = ("use sh::proto::KeySet;\nstruct Local;\n"
                      "impl KeySet for Local { fn contains(&self) -> bool { true } }")
            (root / "client.rs").write_text(source)
            start = source.index("KeySet for")
            impl_span = {"is_primary": True, "file_name": "client.rs", "byte_start": start,
                         "byte_end": start + len("KeySet"), "expansion": None}
            rows = [
                artifact_row("am#1"),
                artifact_row("eg#1"),
                dep_msg_row("am#1", "use of deprecated function `sh::proto::parse`: cma-boundary-use sh"),
                dep_msg_row("eg#1", "use of deprecated function `sh::proto::parse`: cma-boundary-use sh"),
                dep_msg_row("am#1", "use of deprecated trait `sh::proto::KeySet`: cma-boundary-use sh",
                            spans=[impl_span]),
                dep_msg_row("eg#1", "use of deprecated trait `sh::proto::KeySet`: cma-boundary-use sh"),
            ]
            with redirect_stdout(io.StringIO()):
                one_side = references.observations([*rows, finished_row()], callers, {"sh": cat}, root=root)
            self.assertEqual(one_side, [
                "F2 unobserved sh::proto::KeySet::contains [trait-definition]: required member implementation "
                "observed only on agent-manager; review its placement"
            ])

            rows.append(dep_msg_row("eg#1", "use of deprecated trait `sh::proto::KeySet`: cma-boundary-use sh",
                                    spans=[impl_span]))
            buf = io.StringIO()
            with redirect_stdout(buf):
                problems = references.observations([*rows, finished_row()], callers, {"sh": cat}, root=root)
        self.assertEqual(problems, [])
        out = buf.getvalue()
        self.assertIn("F2 unobserved sh::proto [structural-parent]: module path not directly warned by rustc; "
                      "members observed on agent-manager, event-gateway", out)
        self.assertIn("F2 unobserved sh::proto::KeySet::contains [trait-definition]: no direct call diagnostic; "
                      "required member implemented on agent-manager, event-gateway", out)

    def test_unobserved_categories_separated_and_no_serde_credit(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "dead_mod", "inner": {"module": {"items": [2]}}},
                2: {"name": "dead_fn", "inner": {"function": {}}},
                3: {"name": "one_mod", "inner": {"module": {"items": [4]}}},
                4: {"name": "eg_fn", "inner": {"function": {}}},
                5: {"name": "KeySet", "inner": {"trait": {"items": [6, 7]}}},
                6: {"name": "contains", "inner": {"function": {"has_body": False}}},
                7: {"name": "unused_default", "inner": {"function": {"has_body": True}}},
                8: {"name": "UnusedTrait", "inner": {"trait": {"items": [9]}}},
                9: {"name": "op", "inner": {"function": {"has_body": False}}},
                10: {"name": "Wire", "inner": {"struct": {"kind": {"plain": {"fields": [11]}}, "impls": [12, 13]}}},
                11: {"name": "wire_field", "inner": {"struct_field": {}}},
                12: {"name": None, "inner": {"impl": {"trait": {"path": "Serialize", "id": 90}, "items": []}}},
                13: {"name": None, "inner": {"impl": {"trait": {"path": "Deserialize", "id": 91}, "items": []}}},
                14: {"name": "PlainCfg", "inner": {"struct": {"kind": {"plain": {"fields": [15]}}, "impls": []}}},
                15: {"name": "ttl", "inner": {"struct_field": {}}},
                16: {"name": "feat_gated", "attrs": [{"other": '#[attr = CfgTrace([NameValue { name: "feature", value: Some("test-support"), span: a.rs }])]'}],
                     "inner": {"function": {}}},
                17: {"name": "test_hook", "inner": {"function": {}}},
            },
            paths={
                "90": {"crate_id": 1, "path": ["serde", "ser", "Serialize"], "kind": "trait"},
                "91": {"crate_id": 1, "path": ["serde", "de", "Deserialize"], "kind": "trait"},
            },
            root_items=[1, 3, 5, 8, 10, 14, 16, 17],
        )
        cat = references.crate_catalog(doc)
        uses = {
            "sh::one_mod::eg_fn": {"event-gateway"},
            "sh::KeySet": {"agent-manager", "event-gateway"},
            "sh::Wire": {"agent-manager", "event-gateway"},
            "sh::PlainCfg": {"agent-manager", "event-gateway"},
        }
        reports = {
            full: (category, blocking, line)
            for full, category, blocking, line in references.classify_unobserved(
                {"sh": cat}, uses, nonprod_uses={"sh::test_hook": {"agent-manager"}}, prod_features={"sh": {"default"}}
            )
        }
        # Trait mentions alone give no credit to required members.
        self.assertEqual(reports["sh::KeySet::contains"][:2], ("trait-definition", True))
        # Default trait method with body is refused as callable (never exempted!):
        self.assertEqual(reports["sh::KeySet::unused_default"][:2], ("callable", True))
        # Structural parents with 0 or 1 side are refused:
        self.assertEqual(reports["sh::dead_mod"][:2], ("structural-parent", True))
        self.assertEqual(reports["sh::one_mod"][:2], ("structural-parent", True))
        # Unused trait + required item refused as trait-definition:
        self.assertEqual(reports["sh::UnusedTrait"][:2], ("trait-definition", True))
        self.assertEqual(reports["sh::UnusedTrait::op"][:2], ("trait-definition", True))
        # Serialization field with no proven caller refused as serialization (no credit!):
        self.assertEqual(reports["sh::Wire::wire_field"][:2], ("serialization", True))
        # Non-serde unread field refused as unobserved:
        self.assertEqual(reports["sh::PlainCfg::ttl"][:2], ("unobserved", True))
        # Dead function refused as callable:
        self.assertEqual(reports["sh::dead_mod::dead_fn"][:2], ("callable", True))
        # Feature-gated and nonprod-only entries refused as test-only:
        self.assertEqual(reports["sh::feat_gated"][:2], ("test-only", True))
        self.assertEqual(reports["sh::test_hook"][:2], ("test-only", True))

    def test_single_side_additions_always_refused(self):
        doc = make_doc(
            "sh",
            {
                1: {"name": "SharedMode", "inner": {"enum": {"variants": [2, 3], "impls": [4]}}},
                2: {"name": "A", "inner": {"variant": {"kind": "plain"}}},
                3: {"name": "B", "inner": {"variant": {"kind": "plain"}}},
                4: {"name": None, "inner": {"impl": {"trait": None, "items": [5, 6]}}},
                5: {"name": "parse", "inner": {"function": {}}},
                6: {"name": "eg_only_label", "inner": {"function": {}}},
                7: {"name": "format_audit_endpoint", "inner": {"function": {}}},
                8: {"name": "WireEvent", "inner": {"enum": {"variants": [9], "impls": [12, 13]}}},
                9: {"name": "Bind", "inner": {"variant": {"kind": {"struct": {"fields": [10, 11]}}}}},
                10: {"name": "identity", "inner": {"struct_field": {}}},
                11: {"name": "eg_trace_tag", "inner": {"struct_field": {}}},
                12: {"name": None, "inner": {"impl": {"trait": {"path": "Serialize", "id": 90}, "items": []}}},
                13: {"name": None, "inner": {"impl": {"trait": {"path": "Deserialize", "id": 91}, "items": []}}},
            },
            paths={
                "90": {"crate_id": 1, "path": ["serde", "ser", "Serialize"], "kind": "trait"},
                "91": {"crate_id": 1, "path": ["serde", "de", "Deserialize"], "kind": "trait"},
            },
            root_items=[1, 7, 8],
        )
        cat = references.crate_catalog(doc)
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        rows = [
            artifact_row("am#1"),
            artifact_row("eg#1"),
            # Both sides use SharedMode, A, B, parse, WireEvent, Bind, Bind::identity
            dep_msg_row("am#1", "use of deprecated enum `sh::SharedMode`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated enum `sh::SharedMode`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated unit variant `sh::SharedMode::A`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated unit variant `sh::SharedMode::A`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated unit variant `sh::SharedMode::B`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated unit variant `sh::SharedMode::B`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated associated function `sh::SharedMode::parse`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated associated function `sh::SharedMode::parse`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated enum `sh::WireEvent`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated enum `sh::WireEvent`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated variant `sh::WireEvent::Bind`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated variant `sh::WireEvent::Bind`: cma-boundary-use sh"),
            dep_msg_row("am#1", "use of deprecated field `sh::WireEvent::Bind::identity`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated field `sh::WireEvent::Bind::identity`: cma-boundary-use sh"),
            # EG-only additions: method on shared type, neutral standalone helper, and serde variant field
            dep_msg_row("eg#1", "use of deprecated method `sh::SharedMode::eg_only_label`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated function `sh::format_audit_endpoint`: cma-boundary-use sh"),
            dep_msg_row("eg#1", "use of deprecated field `sh::WireEvent::Bind::eg_trace_tag`: cma-boundary-use sh"),
            finished_row(),
        ]
        buf = io.StringIO()
        with redirect_stdout(buf):
            problems = references.observations(rows, callers, {"sh": cat})
        self.assertEqual(problems, [
            "F2 sh::SharedMode::eg_only_label: only event-gateway references it, move it to that side",
            "F2 sh::WireEvent::Bind::eg_trace_tag: only event-gateway references it, move it to that side",
            "F2 sh::format_audit_endpoint: only event-gateway references it, move it to that side",
        ])

    def test_incomplete_build_raises_error(self):
        shared = {"sh": {"f": {"f"}}}
        callers = {"am#1": "agent-manager", "eg#1": "event-gateway"}
        # Missing eg#1 artifact -> must fail as incomplete.
        rows = [
            artifact_row("am#1"),
            dep_msg_row("am#1", "use of deprecated function `sh::f`: cma-boundary-use sh"),
            finished_row(True),
        ]
        with self.assertRaisesRegex(ValueError, "incomplete production reference check"):
            references.observations(rows, callers, shared)
        # build-finished success=False -> must fail as incomplete.
        rows_fail = [artifact_row("am#1"), artifact_row("eg#1"), finished_row(False)]
        with self.assertRaisesRegex(ValueError, "incomplete production reference check"):
            references.observations(rows_fail, callers, shared)


if __name__ == "__main__":
    unittest.main()
