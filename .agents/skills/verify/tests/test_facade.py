"""Public facade checks with document-local IDs and separate Rust namespaces."""

from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import boundary_pipeline
import rust_surface
from refusals import Refusal
from rust_surface import facade_reexports


def package(name, lib, dependencies=()):
    return {
        "manifest_path": f"/fixture/{name}/Cargo.toml",
        "edition": "2021",
        "targets": [{"kind": ["lib"], "name": lib}],
        "dependencies": [
            {"name": target, "path": f"/fixture/{target}", "rename": alias, "kind": kind}
            for target, alias, kind in dependencies
        ],
    }


DIRECTIONS = {"layer1": ["layer2"], "layer2": ["layer3"], "layer3": []}
LAYERS = {"facade": "layer2", "adapter": "layer3", "helper": "helper", "wire": "wire"}
PACKAGES = {
    "facade": package("facade", "facade", [
        ("adapter", "lower_alias", None), ("helper", None, None), ("wire", None, None),
    ]),
    "adapter": package("adapter", "adapter_lib", [("wire", None, None)]),
    "helper": package("helper", "helper", [("adapter", "adapter_here", None)]),
    "wire": package("wire", "wire"),
}


def item(key, item_name, item_kind, **body):
    return {"id": key, "name": item_name, "crate_id": 0, "visibility": "public", "attrs": [],
            "inner": {item_kind: body}}


def use(key, name, source, target, *, glob=False):
    return item(key, None, "use", name=name, source=source, id=target, is_glob=glob)


def summary(crate, kind, *path):
    return {"crate_id": crate, "kind": kind, "path": list(path)}


def document(lib, children, definitions, paths, dependencies=(), *, private=False):
    root = item(0, lib, "module", is_crate=True, items=children, is_stripped=False)
    return {
        "root": 0, "format_version": 61, "includes_private": private,
        "target": {"triple": "aarch64-apple-darwin"},
        "index": {str(entry["id"]): entry for entry in [root, *definitions]},
        "paths": {"0": summary(0, "module", lib), **paths},
        "external_crates": {str(key): {"name": name} for key, name in dependencies},
    }


class FacadeTests(unittest.TestCase):
    def check(self, doc, workspace=None, packages=PACKAGES):
        return facade_reexports("facade", doc, packages, DIRECTIONS, LAYERS, workspace)

    def test_module_alias_and_glob_use_the_dependency_document(self):
        facade = document("facade", [1, 2], [
            use(1, "Renamed", "helper::inner", 8),
            use(2, "inner", "helper::inner", 8, glob=True),
        ], {"8": summary(1, "module", "helper", "inner")}, [(1, "helper")])
        helper = document("helper", [1], [
            item(1, "inner", "module", is_crate=False, items=[2], is_stripped=False),
            use(2, "Exposed", "adapter_here::Shared", 8),
        ], {"1": summary(0, "module", "helper", "inner"),
            "8": summary(1, "struct", "wire", "Shared")}, [(1, "wire")])
        self.assertEqual(self.check(facade), [
            "F1 facade cannot inspect facade::* using workspace rustdoc for helper::inner",
            "F1 facade cannot inspect facade::Renamed using workspace rustdoc for helper::inner",
        ])
        self.assertEqual(self.check(facade, {"helper": helper}), [
            "F1 facade re-export facade::Exposed exposes wire::Shared (via adapter)",
            "F1 facade re-export facade::Renamed::Exposed exposes wire::Shared (via adapter)",
        ])

    def test_explicit_binding_must_cover_the_value_namespace_to_hide_a_unit_struct(self):
        facade = document("facade", [1, 2], [
            use(1, "private", "private", 3, glob=True),
            use(2, "Selected", "::wire::Selected", 10),
            {**item(3, "private", "module", is_crate=False, items=[4], is_stripped=True),
             "visibility": "crate"},
            use(4, "Selected", "::lower_alias::Lower", 11),
        ], {"10": summary(1, "struct", "wire", "Selected"),
            "11": summary(2, "struct", "adapter_lib", "Lower")}, [(1, "wire"), (2, "adapter_lib")])
        adapter = document("adapter_lib", [1], [item(1, "Lower", "struct", kind="unit")],
                           {"1": summary(0, "struct", "adapter_lib", "Lower")})
        wire = document("wire", [1], [item(1, "Selected", "struct", kind="unit")],
                        {"1": summary(0, "struct", "wire", "Selected")})
        inputs = {"wire": wire, "adapter_lib": adapter}
        self.assertEqual(self.check(facade, inputs), [])

        wire["index"]["1"]["inner"]["struct"]["kind"] = {"plain": {"fields": [], "has_stripped_fields": False}}
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Selected exposes adapter_lib::Lower (owner adapter)",
        ])

        adapter["index"]["0"]["inner"]["module"]["items"].append(2)
        adapter["index"]["2"] = item(2, "Lower", "macro", source="macro_rules! Lower { () => {} }")
        adapter["paths"]["2"] = summary(0, "macro", "adapter_lib", "Lower")
        facade["index"]["3"]["inner"]["module"]["items"].append(5)
        facade["index"]["5"] = use(5, "Selected", "::lower_alias::Lower", 12)
        facade["paths"]["12"] = summary(2, "macro", "adapter_lib", "Lower")
        wire["index"]["1"]["inner"]["struct"]["kind"] = "unit"
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Selected exposes adapter_lib::Lower (owner adapter)",
        ])

    def test_unqualified_unit_struct_import_leaves_constructor_resolution_open(self):
        facade = document("facade", [1, 2], [
            use(1, "private", "private", 3, glob=True),
            use(2, "Selected", "wire::Selected", 10),
            {**item(3, "private", "module", is_crate=False, items=[4], is_stripped=True),
             "visibility": "crate"},
            use(4, "Selected", "::lower_alias::Lower", 11),
        ], {"10": summary(1, "struct", "wire", "Selected"),
            "11": summary(2, "struct", "adapter_lib", "Lower")}, [(1, "wire"), (2, "adapter_lib")])
        wire = document("wire", [1], [item(1, "Selected", "struct", kind="unit")],
                        {"1": summary(0, "struct", "wire", "Selected")})
        adapter = document("adapter_lib", [1], [item(1, "Lower", "struct", kind="unit")],
                           {"1": summary(0, "struct", "adapter_lib", "Lower")})
        self.assertEqual(self.check(facade, {"wire": wire, "adapter_lib": adapter}), [
            "F1 facade cannot resolve the glob collision at facade::Selected "
            "for adapter_lib::Lower (owner adapter) using workspace rustdoc",
        ])

    def test_alias_scope_accounts_for_explicit_module_imports(self):
        facade = document("facade", [1, 2, 3], [
            use(1, "lower_alias", "wire::module", 7),
            use(2, "ThroughLocal", "lower_alias::Selected", 8),
            use(3, "ThroughLower", "::lower_alias::Selected", 8),
        ], {"7": summary(1, "module", "wire", "module"),
            "8": summary(1, "struct", "wire", "module", "Selected")}, [(1, "wire")])
        wire = document("wire", [5], [
            item(5, "module", "module", is_crate=False, items=[2], is_stripped=False),
            item(2, "Selected", "struct", kind="unit"),
        ], {"5": summary(0, "module", "wire", "module"),
            "2": summary(0, "struct", "wire", "module", "Selected")})
        self.assertEqual(self.check(facade, {"wire": wire}), [
            "F1 facade re-export facade::ThroughLower exposes wire::module::Selected (via adapter)",
        ])

    def test_external_type_alias_walk_reaches_lower_owner_under_generic_alias(self):
        facade = document("facade", [1], [
            item(1, "Def", "type_alias", type={"resolved_path": {"path": "helper::Alias", "id": 8, "args": None}}),
        ], {"8": summary(1, "type_alias", "helper", "Alias")}, [(1, "helper")])
        helper = document("helper", [1], [
            item(1, "Alias", "type_alias",
                 type={"resolved_path": {"path": "adapter_here::Lower", "id": 8, "args": None}}),
        ], {"1": summary(0, "type_alias", "helper", "Alias"),
            "8": summary(1, "struct", "adapter_lib", "Lower")}, [(1, "adapter_lib")])
        self.assertEqual(self.check(facade, {"helper": helper}), [
            "F1 facade type-alias facade::Def exposes adapter_lib::Lower (owner adapter)",
        ])

    def test_dev_and_build_edges_do_not_make_wire_publicly_available(self):
        facade = document("facade", [1], [use(1, "Routed", "private::Shared", 2)],
                          {"2": summary(1, "struct", "wire", "Shared")}, [(1, "wire")])
        for kind in ("dev", "build", None):
            with self.subTest(wire_dependency_kind=kind):
                edge = package("facade", "facade", [("adapter", "lower_alias", None), ("wire", None, kind)])
                packages = {**PACKAGES, "facade": edge}
                self.assertEqual(self.check(facade, packages=packages), [] if kind is None else [
                    "F1 facade re-export facade::Routed exposes wire::Shared (owner wire)",
                ])

    def test_private_document_resolves_winner_and_keeps_a_split_binding(self):
        facade = document("facade", [1, 2], [
            use(1, "input", "lower_alias::input", 7, glob=True),
            use(2, "Selected", "wire::Selected", 8),
        ], {"7": summary(1, "module", "adapter_lib", "input"),
            "8": summary(2, "struct", "wire", "Selected")}, [(1, "adapter_lib"), (2, "wire")],
            private=True)
        adapter = document("adapter_lib", [1, 3], [
            item(1, "input", "module", items=[2]),
            use(2, "Selected", "super::Lower", 3),
            item(3, "Lower", "struct", kind="unit"),
        ], {"1": summary(0, "module", "adapter_lib", "input"),
            "3": summary(0, "struct", "adapter_lib", "Lower")}, private=True)
        wire = document("wire", [1], [item(1, "Selected", "struct", kind="unit")],
                        {"1": summary(0, "struct", "wire", "Selected")}, private=True)
        inputs = {"adapter_lib": adapter, "wire": wire}
        self.assertEqual(self.check(facade, inputs), [])
        # Private explicit imports can hide a public glob from a caller.
        facade["index"]["2"]["visibility"] = "crate"
        self.assertEqual(self.check(facade, inputs), [])
        # A named-field structure binds the type but does not bind a value.
        wire["index"]["1"]["inner"]["struct"]["kind"] = {"plain": {"fields": []}}
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Selected exposes adapter_lib::Lower (owner adapter)",
        ])

    def test_hidden_glob_provenance_survives_named_reexport_and_type_alias(self):
        facade = document("facade", [1, 3, 4, 5], [
            {**item(1, "private", "module", items=[2]), "visibility": "crate"},
            {**use(2, "inner", "lower_alias::inner", 7, glob=True),
             "attrs": [{"other": "#[doc(hidden)]"}]},
            use(3, "ViaHidden", "private::Selected", 8),
            item(4, "ViaType", "type_alias",
                 type={"resolved_path": {"path": "self::private::Selected", "id": 8, "args": None}}),
            use(5, "Direct", "wire::Selected", 8),
        ], {"7": summary(1, "module", "adapter_lib", "inner"),
            "8": summary(2, "struct", "wire", "Selected")}, [(1, "adapter_lib"), (2, "wire")],
            private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "inner", "module", items=[2]),
            use(2, "Selected", "wire::Selected", 8),
        ], {"1": summary(0, "module", "adapter_lib", "inner"),
            "8": summary(1, "struct", "wire", "Selected")}, [(1, "wire")], private=True)
        self.assertEqual(self.check(facade, {"adapter_lib": adapter}), [
            "F1 facade re-export facade::ViaHidden exposes wire::Selected (via adapter)",
            "F1 facade type-alias facade::ViaType exposes wire::Selected (via adapter)",
        ])

    def test_same_definition_through_lower_glob_and_direct_wire_import(self):
        facade = document("facade", [1, 2], [
            use(1, "inner", "lower_alias::inner", 7, glob=True),
            use(2, "Selected", "wire::Selected", 8),
        ], {"7": summary(1, "module", "adapter_lib", "inner"),
            "8": summary(2, "struct", "wire", "Selected")}, [(1, "adapter_lib"), (2, "wire")],
            private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "inner", "module", items=[2]),
            use(2, "Selected", "wire::Selected", 8),
        ], {"1": summary(0, "module", "adapter_lib", "inner"),
            "8": summary(1, "struct", "wire", "Selected")}, [(1, "wire")], private=True)
        wire = document("wire", [1], [item(1, "Selected", "struct", kind="unit")],
                        {"1": summary(0, "struct", "wire", "Selected")}, private=True)
        inputs = {"adapter_lib": adapter, "wire": wire}
        self.assertEqual(self.check(facade, inputs), [])
        facade["index"]["0"]["inner"]["module"]["items"].remove(2)
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Selected exposes wire::Selected (via adapter)",
        ])

    def test_module_path_through_private_glob_keeps_route_and_explicit_priority(self):
        facade = document("facade", [1, 2, 3, 4], [
            {**item(1, "bridge", "module", items=[5]), "visibility": "crate"},
            {**use(2, "bridge", "self::bridge", 1, glob=True), "visibility": "crate"},
            use(3, "Named", "deep::Selected", 8),
            item(4, "Alias", "type_alias",
                 type={"resolved_path": {"path": "self::deep::Selected", "id": 8, "args": None}}),
            use(5, "transport", "lower_alias::transport", 7, glob=True),
        ], {"1": summary(0, "module", "facade", "bridge"),
            "7": summary(1, "module", "adapter_lib", "transport"),
            "8": summary(2, "struct", "wire", "Selected"),
            "9": summary(2, "module", "wire", "direct")}, [(1, "adapter_lib"), (2, "wire")], private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "transport", "module", items=[2]),
            use(2, "deep", "wire::direct", 8),
        ], {"1": summary(0, "module", "adapter_lib", "transport"),
            "8": summary(1, "module", "wire", "direct")}, [(1, "wire")], private=True)
        wire = document("wire", [1, 2], [
            item(1, "direct", "module", items=[3]),
            item(2, "Selected", "struct", kind="unit"),
            use(3, "Selected", "super::Selected", 2),
        ], {"1": summary(0, "module", "wire", "direct"),
            "2": summary(0, "struct", "wire", "Selected")}, private=True)
        inputs = {"adapter_lib": adapter, "wire": wire}
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Named exposes wire::Selected (via adapter)",
            "F1 facade type-alias facade::Alias exposes wire::Selected (via adapter)",
        ])
        facade["index"]["6"] = {**use(6, "deep", "wire::direct", 9), "visibility": "crate"}
        facade["index"]["0"]["inner"]["module"]["items"].append(6)
        self.assertEqual(self.check(facade, inputs), [])

    def test_glob_module_shadows_extern_prelude_in_type_path_only(self):
        facade = document("facade", [1, 2, 3, 4, 5], [
            {**item(1, "local", "module", items=[6]), "visibility": "crate"},
            {**use(2, "local", "self::local", 1, glob=True), "visibility": "crate"},
            use(3, "Local", "self::lower_alias::Selected", 8),
            use(4, "External", "::lower_alias::transport::Selected", 8),
            item(5, "Alias", "type_alias",
                 type={"resolved_path": {"path": "lower_alias::Selected", "id": 8, "args": None}}),
            use(6, "lower_alias", "wire::direct", 9),
        ], {"1": summary(0, "module", "facade", "local"),
            "8": summary(2, "struct", "wire", "Selected"),
            "9": summary(2, "module", "wire", "direct")}, [(1, "adapter_lib"), (2, "wire")], private=True)
        wire = document("wire", [1], [
            item(1, "direct", "module", items=[2]),
            item(2, "Selected", "struct", kind="unit"),
        ], {"1": summary(0, "module", "wire", "direct"),
            "2": summary(0, "struct", "wire", "Selected")}, private=True)
        self.assertEqual(self.check(facade, {"wire": wire}), [
            "F1 facade re-export facade::External exposes wire::Selected (via adapter)",
        ])

    def test_external_tuple_constructor_shadow_depends_on_field_visibility(self):
        facade = document("facade", [1, 2], [
            use(1, "exports", "lower_alias::exports", 9, glob=True),
            use(2, "Pair", "wire::Pair", 8),
        ], {"8": summary(2, "struct", "wire", "Pair"),
            "9": summary(1, "module", "adapter_lib", "exports")}, [(1, "adapter_lib"), (2, "wire")], private=True)
        adapter = document("adapter_lib", [1, 2], [
            item(1, "LowerPair", "struct", kind={"tuple": [3]}),
            item(2, "exports", "module", items=[4]),
            item(3, "0", "struct_field"),
            use(4, "Pair", "super::LowerPair", 1),
        ], {"1": summary(0, "struct", "adapter_lib", "LowerPair"),
            "2": summary(0, "module", "adapter_lib", "exports")}, private=True)
        wire = document("wire", [1], [
            item(1, "Pair", "struct", kind={"tuple": [2]}),
            item(2, "0", "struct_field"),
        ], {"1": summary(0, "struct", "wire", "Pair")}, private=True)
        inputs = {"adapter_lib": adapter, "wire": wire}
        self.assertEqual(self.check(facade, inputs), [])
        wire["index"]["2"]["visibility"] = "crate"
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Pair exposes adapter_lib::LowerPair (owner adapter)",
        ])

    def test_enum_glob_shadows_record_and_keeps_tuple_constructor(self):
        facade = document("facade", [1, 2, 3], [
            use(1, "Cases", "lower_alias::Cases", 9, glob=True),
            item(2, "Record", "type_alias", type={"primitive": "u8"}),
            item(3, "Tuple", "type_alias", type={"primitive": "u8"}),
        ], {"9": summary(1, "enum", "adapter_lib", "Cases")}, [(1, "adapter_lib")], private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "Cases", "enum", variants=[2, 3]),
            {**item(2, "Record", "variant", kind={"struct": {"fields": []}}), "visibility": "default"},
            {**item(3, "Tuple", "variant", kind={"tuple": []}), "visibility": "default"},
        ], {"1": summary(0, "enum", "adapter_lib", "Cases"),
            "2": summary(0, "variant", "adapter_lib", "Cases", "Record"),
            "3": summary(0, "variant", "adapter_lib", "Cases", "Tuple")}, private=True)
        self.assertEqual(self.check(facade, {"adapter_lib": adapter}), [
            "F1 facade re-export facade::Tuple exposes adapter_lib::Cases::Tuple (owner adapter)",
        ])

    def test_private_enum_prefix_and_glob_keep_the_lower_route(self):
        facade = document("facade", [1, 2, 3, 4], [
            {**use(1, "Cases", "lower_alias::shared::Cases", 10), "visibility": "crate"},
            use(2, "ViaEnum", "Cases::Unit", 11),
            {**use(3, "shared", "lower_alias::shared", 12, glob=True), "visibility": "crate"},
            use(4, "ViaGlob", "self::Cases::Unit", 11),
        ], {"10": summary(1, "enum", "wire", "Cases"),
            "11": summary(1, "variant", "wire", "Cases", "Unit"),
            "12": summary(2, "module", "adapter_lib", "shared")}, [(1, "wire"), (2, "adapter_lib")], private=True)
        wire = document("wire", [1], [
            item(1, "Cases", "enum", variants=[2]),
            {**item(2, "Unit", "variant", kind="plain"), "visibility": "default"},
        ], {"1": summary(0, "enum", "wire", "Cases"),
            "2": summary(0, "variant", "wire", "Cases", "Unit")}, private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "shared", "module", items=[2]),
            use(2, "Cases", "wire::Cases", 8),
        ], {"1": summary(0, "module", "adapter_lib", "shared"),
            "8": summary(1, "enum", "wire", "Cases")}, [(1, "wire")], private=True)
        inputs = {"wire": wire, "adapter_lib": adapter}
        expected = [
            "F1 facade re-export facade::ViaEnum exposes wire::Cases::Unit (via adapter)",
            "F1 facade re-export facade::ViaGlob exposes wire::Cases::Unit (via adapter)",
        ]
        self.assertEqual(self.check(facade, inputs), expected)
        # Remove the explicit binding; the enum qualifier now comes from a glob.
        facade["index"]["0"]["inner"]["module"]["items"].remove(1)
        self.assertEqual(self.check(facade, inputs), expected)
        # An explicit direct-wire enum binding takes priority over that glob.
        facade["index"]["1"]["inner"]["use"]["source"] = "wire::Cases"
        facade["index"]["0"]["inner"]["module"]["items"].append(1)
        self.assertEqual(self.check(facade, inputs), [])

    def test_repeated_glob_routes_and_type_namespace_filtering(self):
        facade = document("facade", [1, 2, 3, 4, 5], [
            {**use(1, "first", "lower_alias::first", 10, glob=True), "visibility": "crate"},
            {**use(2, "second", "lower_alias::second", 11, glob=True), "visibility": "crate"},
            item(3, "Alias", "type_alias",
                 type={"resolved_path": {"path": "Selected", "id": 12, "args": None}}),
            item(4, "Nested", "type_alias",
                 type={"resolved_path": {"path": "deep::Selected", "id": 12, "args": None}}),
            use(5, "Named", "self::deep::Selected", 12),
        ], {"10": summary(1, "module", "adapter_lib", "first"),
            "11": summary(1, "module", "adapter_lib", "second"),
            "12": summary(2, "struct", "wire", "Selected"),
            "13": summary(3, "module", "std", "fmt")}, [(1, "adapter_lib"), (2, "wire"), (3, "std")],
            private=True)
        adapter = document("adapter_lib", [1, 2], [
            item(1, "first", "module", items=[3, 4]),
            item(2, "second", "module", items=[5, 6]),
            use(3, "Selected", "wire::Selected", 8),
            use(4, "deep", "wire::direct", 9),
            use(5, "Selected", "wire::Selected", 8),
            use(6, "deep", "wire::direct", 9),
        ], {"1": summary(0, "module", "adapter_lib", "first"),
            "2": summary(0, "module", "adapter_lib", "second"),
            "8": summary(1, "struct", "wire", "Selected"),
            "9": summary(1, "module", "wire", "direct")}, [(1, "wire")], private=True)
        wire = document("wire", [1, 2], [
            item(1, "direct", "module", items=[3]),
            item(2, "Selected", "struct", kind="unit"),
            use(3, "Selected", "super::Selected", 2),
        ], {"1": summary(0, "module", "wire", "direct"),
            "2": summary(0, "struct", "wire", "Selected")}, private=True)
        inputs = {"wire": wire, "adapter_lib": adapter}
        expected = [
            "F1 facade re-export facade::Named exposes wire::Selected (via adapter)",
            "F1 facade type-alias facade::Alias exposes wire::Selected (via adapter)",
            "F1 facade type-alias facade::Nested exposes wire::Selected (via adapter)",
        ]
        self.assertEqual(self.check(facade, inputs), expected)
        # An unrelated opaque glob cannot erase an inspectable lower candidate.
        facade["index"]["6"] = {**use(6, "fmt", "std::fmt", 13, glob=True), "visibility": "crate"}
        facade["index"]["0"]["inner"]["module"]["items"].append(6)
        self.assertEqual(self.check(facade, inputs), [
            f"F1 facade cannot resolve the glob route at facade::{name} for wire::Selected (via adapter) "
            "using workspace rustdoc" for name in ("Alias", "Named", "Nested")
        ])
        # A locally defined function with the same name supplies only the
        # value namespace and cannot displace the lower type alias.
        facade["index"]["0"]["inner"]["module"]["items"].remove(6)
        facade["index"]["0"]["inner"]["module"]["items"].remove(2)
        facade["index"]["0"]["inner"]["module"]["items"].extend([7, 8])
        facade["index"]["7"] = {**item(7, "local", "module", items=[9]), "visibility": "crate"}
        facade["index"]["8"] = {**use(8, "local", "self::local", 7, glob=True), "visibility": "crate"}
        facade["index"]["9"] = item(9, "Selected", "function")
        self.assertEqual(self.check(facade, inputs), expected)

    def test_named_enum_variants_block_only_their_proven_namespaces(self):
        facade = document("facade", [1, 2, 3], [
            use(1, "members", "lower_alias::members", 10, glob=True),
            use(2, "Unit", "wire::Cases::Unit", 11),
            use(3, "Record", "wire::Cases::Record", 12),
        ], {"10": summary(1, "module", "adapter_lib", "members"),
            "11": summary(2, "variant", "wire", "Cases", "Unit"),
            "12": summary(2, "variant", "wire", "Cases", "Record")}, [(1, "adapter_lib"), (2, "wire")],
            private=True)
        adapter = document("adapter_lib", [1, 2, 3], [
            item(1, "members", "module", items=[4, 5]),
            item(2, "Lower", "struct", kind="unit"),
            item(3, "LowerRecord", "struct", kind={"plain": {"fields": []}}),
            use(4, "Unit", "super::Lower", 2),
            use(5, "Record", "super::LowerRecord", 3),
        ], {"1": summary(0, "module", "adapter_lib", "members"),
            "2": summary(0, "struct", "adapter_lib", "Lower"),
            "3": summary(0, "struct", "adapter_lib", "LowerRecord")}, private=True)
        wire = document("wire", [1], [
            item(1, "Cases", "enum", variants=[2, 3]),
            {**item(2, "Unit", "variant", kind="plain"), "visibility": "default"},
            {**item(3, "Record", "variant", kind={"struct": {"fields": []}}), "visibility": "default"},
        ], {"1": summary(0, "enum", "wire", "Cases"),
            "2": summary(0, "variant", "wire", "Cases", "Unit"),
            "3": summary(0, "variant", "wire", "Cases", "Record")}, private=True)
        inputs = {"wire": wire, "adapter_lib": adapter}
        self.assertEqual(self.check(facade, inputs), [])
        # A matching named forwarding import also preserves both namespaces.
        facade["index"]["0"]["inner"]["module"]["items"].extend([4, 5])
        facade["index"]["4"] = use(4, "Unit", "self::inner::Unit", 11)
        facade["index"]["5"] = {**item(5, "inner", "module", items=[2]), "visibility": "crate"}
        facade["index"]["0"]["inner"]["module"]["items"].remove(2)
        self.assertEqual(self.check(facade, inputs), [])
        # A record variant cannot shadow a competing tuple constructor.
        adapter["index"]["3"]["inner"]["struct"]["kind"] = {"tuple": [6]}
        adapter["index"]["6"] = item(6, "0", "struct_field")
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Record exposes adapter_lib::LowerRecord (owner adapter)",
        ])
        wire["index"]["2"]["attrs"] = ["non_exhaustive"]
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Record exposes adapter_lib::LowerRecord (owner adapter)",
            "F1 facade re-export facade::Unit exposes adapter_lib::Lower (owner adapter)",
        ])

    def test_local_tuple_constructor_visibility_controls_shadowing(self):
        facade = document("facade", [1, 2, 3], [
            use(1, "members", "lower_alias::members", 10, glob=True),
            {**item(2, "inner", "module", items=[4]), "visibility": "crate"},
            use(3, "Seq", "self::inner::Seq", 4),
            item(4, "Seq", "struct", kind={"tuple": [5]}),
            {**item(5, "0", "struct_field"), "visibility": "crate"},
        ], {"4": summary(0, "struct", "facade", "inner", "Seq"),
            "10": summary(1, "module", "adapter_lib", "members")}, [(1, "adapter_lib")], private=True)
        adapter = document("adapter_lib", [1, 2], [
            item(1, "members", "module", items=[3]),
            item(2, "Lower", "struct", kind={"tuple": [4]}),
            use(3, "Seq", "super::Lower", 2),
            item(4, "0", "struct_field"),
        ], {"1": summary(0, "module", "adapter_lib", "members"),
            "2": summary(0, "struct", "adapter_lib", "Lower")}, private=True)
        inputs = {"adapter_lib": adapter}
        self.assertEqual(self.check(facade, inputs), [])
        # The private field is restricted to the inner module, so its parent
        # can import the type but cannot import its constructor.
        facade["index"]["5"]["visibility"] = {"restricted": {"parent": 2, "path": "::inner"}}
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Seq exposes adapter_lib::Lower (owner adapter)",
        ])
        # A direct declaration in the parent always binds its private ctor.
        facade["index"]["0"]["inner"]["module"]["items"] = [1, 4]
        facade["index"]["2"]["inner"]["module"]["items"] = []
        facade["index"]["5"]["visibility"] = {"restricted": {"parent": 0, "path": "::"}}
        self.assertEqual(self.check(facade, inputs), [])

    def test_nonexhaustive_attribute_and_private_lower_constructor(self):
        facade = document("facade", [1, 2], [
            use(1, "members", "lower_alias::members", 10, glob=True),
            use(2, "Seq", "wire::Seq", 11),
        ], {"10": summary(1, "module", "adapter_lib", "members"),
            "11": summary(2, "struct", "wire", "Seq")}, [(1, "adapter_lib"), (2, "wire")], private=True)
        adapter = document("adapter_lib", [1, 2], [
            item(1, "members", "module", items=[3]),
            item(2, "Lower", "struct", kind={"tuple": [4]}),
            use(3, "Seq", "super::Lower", 2),
            item(4, "0", "struct_field"),
        ], {"1": summary(0, "module", "adapter_lib", "members"),
            "2": summary(0, "struct", "adapter_lib", "Lower")}, private=True)
        wire = document("wire", [1], [
            {**item(1, "Seq", "struct", kind={"tuple": [2]}), "attrs": ["non_exhaustive"]},
            item(2, "0", "struct_field"),
        ], {"1": summary(0, "struct", "wire", "Seq")}, private=True)
        inputs = {"wire": wire, "adapter_lib": adapter}
        self.assertEqual(self.check(facade, inputs), [
            "F1 facade re-export facade::Seq exposes adapter_lib::Lower (owner adapter)",
        ])
        # A lower constructor with a private field cannot reach a public client.
        # The explicit type-only binding can therefore hide the entire glob.
        adapter["index"]["4"]["visibility"] = "crate"
        self.assertEqual(self.check(facade, inputs), [])
        adapter["index"]["4"]["visibility"] = "public"
        wire["index"]["1"]["attrs"] = []
        self.assertEqual(self.check(facade, inputs), [])

    def test_nonexhaustive_variant_glob_keeps_only_public_bindings(self):
        facade = document("facade", [1, 2], [
            use(1, "Cases", "lower_alias::Cases", 10, glob=True),
            item(2, "Later", "type_alias", type={"primitive": "u8"}),
        ], {"10": summary(1, "enum", "adapter_lib", "Cases")}, [(1, "adapter_lib")], private=True)
        adapter = document("adapter_lib", [1], [
            item(1, "Cases", "enum", variants=[2, 3]),
            {**item(2, "Later", "variant", kind={"tuple": []}),
             "visibility": "default", "attrs": ["non_exhaustive"]},
            {**item(3, "Available", "variant", kind="plain"), "visibility": "default"},
        ], {"1": summary(0, "enum", "adapter_lib", "Cases"),
            "2": summary(0, "variant", "adapter_lib", "Cases", "Later"),
            "3": summary(0, "variant", "adapter_lib", "Cases", "Available")}, private=True)
        self.assertEqual(self.check(facade, {"adapter_lib": adapter}), [
            "F1 facade re-export facade::Available exposes adapter_lib::Cases::Available (owner adapter)",
        ])
        adapter["index"]["2"]["attrs"] = []
        self.assertEqual(self.check(facade, {"adapter_lib": adapter}), [
            "F1 facade re-export facade::Available exposes adapter_lib::Cases::Available (owner adapter)",
            "F1 facade re-export facade::Later exposes adapter_lib::Cases::Later (owner adapter)",
        ])

    def test_lower_route_to_nonworkspace_definition_reports_its_route(self):
        facade = document("facade", [1, 2], [
            use(1, "Indirect", "::lower_alias::Shared", 10),
            use(2, "Direct", "::third_party::Shared", 10),
        ], {"10": summary(1, "struct", "third_party", "Shared")}, [(1, "third_party")], private=True)
        self.assertEqual(self.check(facade), [
            "F1 facade re-export facade::Indirect exposes third_party::Shared (via adapter)",
        ])

    def test_ordinary_nonworkspace_exports_do_not_fail_the_facade_check(self):
        facade = document("facade", [1, 2, 3], [
            use(1, "Formatting", "std::fmt", 7),
            use(2, "num", "std::num", 8, glob=True),
            use(3, "PhantomData", "std::marker::PhantomData", 9),
        ], {"7": summary(1, "module", "std", "fmt"),
            "8": summary(1, "module", "std", "num"),
            "9": summary(1, "struct", "std", "marker", "PhantomData")}, [(1, "std")],
            private=True)
        self.assertEqual(self.check(facade), [])

    def test_private_extern_names_use_module_scope_and_keep_open_routes_visible(self):
        source = (
            "pub mod indirect {\n"
            "    extern crate lower_alias as route;\n"
            "}\n"
            "pub mod direct {\n"
            "    extern crate wire as route;\n"
            "}\n"
            "pub mod collision {\n"
            "    extern crate wire as lower_alias;\n"
            "}\n"
        )
        facade = document("facade", [1, 2, 3, 4], [
            {**item(1, "indirect", "module", items=[5]),
             "span": {"filename": "lib.rs", "begin": [1, 1], "end": [1, 17]}},
            {**item(2, "direct", "module", items=[6]),
             "span": {"filename": "lib.rs", "begin": [4, 1], "end": [4, 15]}},
            {**item(3, "collision", "module", items=[7, 8]),
             "span": {"filename": "lib.rs", "begin": [7, 1], "end": [7, 18]}},
            use(4, "Known", "::lower_alias::Shared", 10),
            use(5, "Named", "self::route::Shared", 10),
            use(6, "Named", "self::route::Shared", 10),
            item(7, "Implicit", "type_alias",
                 type={"resolved_path": {"path": "lower_alias::Shared", "id": 10, "args": None}}),
            item(8, "Rooted", "type_alias",
                 type={"resolved_path": {"path": "::lower_alias::Shared", "id": 10, "args": None}}),
        ], {"10": summary(1, "struct", "wire", "Shared")}, [(1, "wire"), (2, "adapter_lib")],
            private=True)
        adapter = document("adapter_lib", [1], [use(1, "Shared", "::wire::Shared", 8)],
                           {"8": summary(1, "struct", "wire", "Shared")}, [(1, "wire")], private=True)
        wire = document("wire", [1], [item(1, "Shared", "struct", kind="unit")],
                        {"1": summary(0, "struct", "wire", "Shared")}, private=True)
        docs = {"adapter_lib": adapter, "wire": wire}
        known = "F1 facade re-export facade::Known exposes wire::Shared (via adapter)"
        open_name = ("F1 facade cannot resolve the crate qualifier at facade::{}::Named "
                     "for wire::Shared (possible route via adapter) using workspace rustdoc")
        self.assertTrue({
            open_name.format("direct"), open_name.format("indirect"), known,
            "F1 facade type-alias facade::collision::Rooted exposes wire::Shared (via adapter)",
        }.issubset(self.check(facade, docs)))
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "lib.rs").write_text(source, encoding="utf-8")
            self.assertEqual(facade_reexports("facade", facade, PACKAGES, DIRECTIONS, LAYERS, docs,
                                              source_root=root), [
                known,
                "F1 facade re-export facade::indirect::Named exposes wire::Shared (via adapter)",
                "F1 facade type-alias facade::collision::Rooted exposes wire::Shared (via adapter)",
            ])

    def test_documents_keep_public_and_private_runs_in_the_same_resolution(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            target = root / "target"
            (target / "doc").mkdir(parents=True)
            manifest = root / "Cargo.toml"
            calls = []

            def generate(command, *, env, check, timeout):
                calls.append((command, env["CARGO_TARGET_DIR"], check, timeout))
                private = "--document-private-items" in env["RUSTDOCFLAGS"]
                self.assertIn("--document-hidden-items", env["RUSTDOCFLAGS"])
                for lib in ("facade", "adapter_lib"):
                    (target / "doc" / f"{lib}.json").write_text(
                        "private" if private else "public", encoding="utf-8")

            with patch.object(rust_surface.subprocess, "run", side_effect=generate):
                result = rust_surface.documents(PACKAGES, ["facade", "adapter"], manifest, target,
                                                private_output=root / "facade")
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[0], calls[1])
            self.assertEqual(result["facade"].read_text(encoding="utf-8"), "public")
            self.assertEqual((root / "facade" / "facade.json").read_text(encoding="utf-8"), "private")

    def test_boundary_pipeline_passes_dependency_documents_to_the_facade_check(self):
        facade = document("facade", [1], [use(1, "Renamed", "helper::inner", 7)],
                          {"7": summary(1, "module", "helper", "inner")}, [(1, "helper")])
        helper = document("helper", [1], [
            item(1, "inner", "module", is_crate=False, items=[2], is_stripped=False),
            use(2, "Exposed", "adapter_here::Lower", 8),
        ], {"1": summary(0, "module", "helper", "inner"),
            "8": summary(1, "struct", "adapter_lib", "Lower")}, [(1, "adapter_lib")])
        with TemporaryDirectory() as directory:
            root = Path(directory)
            policy = root / ".github/cma-ci/policy/architecture.toml"
            policy.parent.mkdir(parents=True)
            policy.write_text('[directions]\nlayer2 = ["layer3"]\nlayer3 = []\n', encoding="utf-8")
            checkout = SimpleNamespace(root=root, api=root / "api",
                                       environment=lambda: {"CARGO_TARGET_DIR": str(root / "target")})
            paths = {name: root / (name + ".json") for name in ("facade", "helper")}
            docs = {"facade": facade, "helper": helper}
            for doc in docs.values():
                doc["includes_private"] = True

            def read_doc(path, *, private=False):
                self.assertTrue(private)
                self.assertEqual(path.parent.name, "facade")
                return docs[path.stem]

            packages = {name: {**pkg, "metadata": {"cma": {"layer": LAYERS[name], "draft": False}}}
                        for name, pkg in PACKAGES.items()}
            with (patch.object(boundary_pipeline, "architecture"),
                  patch.object(boundary_pipeline, "names"),
                  patch.object(boundary_pipeline, "lint_names"),
                  patch.object(boundary_pipeline.rust, "tool_versions"),
                  patch.object(boundary_pipeline.rust, "documents", return_value=paths),
                  patch.object(boundary_pipeline.rust, "rustdoc", side_effect=read_doc),
                  patch.object(boundary_pipeline.rust, "exports") as charter_exports):
                with self.assertRaises(Refusal) as error:
                    boundary_pipeline.check(checkout, packages, None)
            self.assertEqual(error.exception.code, "BOUNDARY-DIRECTION")
            self.assertEqual(str(error.exception),
                             "F1 facade re-export facade::Renamed::Exposed exposes adapter_lib::Lower (owner adapter)")
            charter_exports.assert_not_called()
