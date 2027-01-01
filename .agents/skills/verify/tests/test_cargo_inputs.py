"""Exercise exact Cargo dependency unit selection and failure handling."""

import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from cargo_inputs import ProofDependency, Target, build
from proof_engine import proof_inputs
from refusals import Refusal


class CargoInputsTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.workspace = Path(directory.name).resolve()
        self.build_dir = self.workspace / "build-cache"
        self.native = self.build_dir / "debug"
        self.target = "aarch64-unknown-linux-gnu"
        self.cross = self.build_dir / self.target / "debug"
        self.messages = []
        self.trace = ""
        self.packages = {}
        self.workspace_dependencies = {}

        self.member = self.package("caller")
        self.lib = self.artifact("caller", "caller", "lib", self.cross, "product", 1,
                                 "libcaller.rlib", deps=[[0, "payload", False, 3],
                                                        [0, "tag", False, 4],
                                                        [0, "build_script_build", False, 10]])
        self.bin = self.artifact("caller", "driver", "bin", self.cross, "binary", 2,
                                 "driver-2", deps=[[0, "payload", False, 3],
                                                   [0, "tag", False, 4],
                                                   [0, "caller", False, 1],
                                                   [0, "build_script_build", False, 10]])
        promoted = self.workspace / "target" / self.target / "debug" / "driver"
        promoted.parent.mkdir(parents=True)
        promoted.write_bytes(self.bin.read_bytes())
        self.messages[-1]["filenames"] = [str(promoted)]
        self.trace += ('0.01s DEBUG cargo::compiler::build_runner::'
                       'compilation_files: Target filenames: [OutputFile { path: '
                       f'{json.dumps(str(self.bin))}, hardlink: Some({json.dumps(str(promoted))}), '
                       'export_path: None, flavor: Normal }]\n')

        self.normal = self.artifact("serde", "serde", "lib", self.cross, "target", 3, "libserde-t.rlib")
        self.artifact("serde", "serde", "lib", self.native, "host", 3, "libserde-h.rlib")
        self.proc = self.artifact("decorate", "decorator_impl", "proc-macro", self.native,
                                  "macro", 4, "libdecorator_impl.dylib")
        self.artifact("dev", "dev", "lib", self.cross, "dev", 7, "libdev.rlib")
        self.artifact("platform", "platform", "lib", self.native, "other", 8, "libplatform.rlib")
        self.artifact("other-serde", "serde", "lib", self.cross, "other", 3, "libother_serde.rlib")

        self.resolve_deps = [self.edge("payload", "serde"), self.edge("payload", "other-serde", "build"),
                             self.edge("tag", "decorate"), self.edge("dev", "dev", "dev"),
                             self.edge("platform", "platform", target='cfg(target_os = "macos")')]
        self.out_dir = self.build_script(self.cross, "present")
        self.build_script(self.native, "wrong")

    def package(self, name):
        if name not in self.packages:
            self.packages[name] = {"id": f"path+file:///fixture/{name}#0.1.0", "name": name,
                                   "manifest_path": str(self.workspace / name / "Cargo.toml"),
                                   "version": "0.1.0", "targets": []}
        return self.packages[name]

    def edge(self, alias, name, kind=None, target=None):
        return {"name": alias, "pkg": self.package(name)["id"], "dep_kinds": [{"kind": kind, "target": target}]}

    def artifact(self, package, target, kind, profile, unit, digest, filename, *, deps=()):
        package = self.package(package)
        info = {"name": target, "kind": [kind], "crate_types": [kind], "edition": "2021",
                "src_path": str(Path(package["manifest_path"]).parent / f"src/{target}.rs")}
        if info not in package["targets"]:
            package["targets"].append(info)
        directory = profile / "build" / package["name"] / unit
        output = directory / "out" / filename
        output.parent.mkdir(parents=True)
        output.touch()
        marker = directory / "fingerprint" / f"{'bin' if kind == 'bin' else 'lib'}-{target}"
        marker.parent.mkdir()
        marker.write_text(digest.to_bytes(8, "little").hex())
        marker.with_suffix(".json").write_text(json.dumps({
            "deps": deps, "features": "[]", "rustflags": [],
        }))
        codegen = dict(opt_level="0", debuginfo=0, debug_assertions=True, overflow_checks=True, test=False)
        self.messages.append({"reason": "compiler-artifact", "package_id": package["id"], "profile": codegen,
                              "target": info, "features": [], "filenames": [str(output)]})
        return output

    def build_script(self, profile, value):
        script = profile / "build/caller/run"
        (script / "out").mkdir(parents=True)
        (script / "fingerprint").mkdir()
        (script / "fingerprint/run-build-script-build-script-build").write_text("0a00000000000000")
        self.messages.append({"reason": "build-script-executed", "package_id": self.member["id"],
                              "out_dir": str(script / "out"), "cfgs": ["build_cfg"],
                              "linked_paths": ["native=/example"], "linked_libs": ["example"],
                              "env": [["BUILD_RECEIPT", value]]})
        return script / "out"

    def collect(self):
        dependencies = {self.member["id"]: self.resolve_deps, **self.workspace_dependencies}
        metadata = {"packages": list(self.packages.values()), "workspace_members": list(dependencies),
                    "workspace_root": str(self.workspace), "build_directory": str(self.build_dir),
                    "resolve": {"nodes": [{"id": key, "deps": edges} for key, edges in dependencies.items()]}}
        stream = "\n".join(map(json.dumps, [*reversed(self.messages), {"reason": "build-finished", "success": True}]))
        with (
            patch.dict("os.environ", {"CARGO_BUILD_TARGET": self.target}),
            patch("cargo_inputs.subprocess.check_output", return_value="host: aarch64-apple-darwin\n"),
            patch("cargo_inputs.subprocess.run", side_effect=[
                subprocess.CompletedProcess([], 0, json.dumps(metadata)),
                subprocess.CompletedProcess([], 0, stream, stderr=self.trace),
            ]) as cargo,
        ):
            targets = build(self.member, self.workspace, self.workspace)
        command = cargo.call_args_list[0].args[0]
        self.assertEqual(command[command.index("--filter-platform") + 1], self.target)
        return targets

    def test_uses_recorded_dependency_units_and_preserves_build_script_inputs(self):
        lib, binary = self.collect()
        self.assertEqual(lib.library_unit, self.lib)
        self.assertEqual(binary.library_unit, self.lib)
        for target in (lib, binary):
            externs = dict(arg.split("=", 1) for flag, arg in zip(target.args, target.args[1:]) if flag == "--extern")
            expected = {"payload": str(self.normal), "tag": str(self.proc)}
            if target is binary:
                expected["caller"] = str(self.lib)
            self.assertEqual(externs, expected)
            self.assertEqual(target.args[target.args.index("--target") + 1], self.target)
            self.assertIn("build_cfg", target.args)
            self.assertIn("native=/example", target.args)
            self.assertIn("example", target.args)
            self.assertEqual(target.env["OUT_DIR"], str(self.out_dir))
            self.assertEqual(target.env["BUILD_RECEIPT"], "present")

    def test_compiler_diagnostic_uses_the_package_name(self):
        directory = self.workspace / "nested/renamed"
        self.member["manifest_path"] = str(directory / "Cargo.toml")
        with (patch.dict("os.environ", {"CARGO_BUILD_TARGET": "unsupported.json"}),
              patch("cargo_inputs.subprocess.check_output", return_value="host: aarch64-apple-darwin\n")):
            with self.assertRaisesRegex(Refusal, "^caller: Cargo inventory") as error:
                build(self.member, self.workspace, self.workspace)
        self.assertEqual(error.exception.code, "INV-COMPILER")

    def set_library_rustflags(self, flags):
        marker = self.lib.parent.parent / "fingerprint/lib-caller.json"
        data = json.loads(marker.read_text())
        data["rustflags"] = flags
        marker.write_text(json.dumps(data))

    def test_replays_effective_rustflags_for_the_unit_that_used_them(self):
        active = ["--cfg=enabled", "--cfg", 'feature="from_flags"']
        self.set_library_rustflags(["--check-cfg=cfg(enabled)", active[0],
                                    "--check-cfg", "cfg(feature)", *active[1:]])
        library, binary = self.collect()
        start = library.args.index(active[0])
        self.assertEqual(library.args[start:start + len(active)], active)
        self.assertFalse(any(flag.startswith("--check-cfg") for flag in library.args))
        self.assertNotIn(active[0], binary.args)

    def test_profile_debug_assertions_are_an_active_cfg(self):
        artifact = next(item for item in self.messages if item.get("filenames") == [str(self.lib)])
        self.assertIn(("debug_assertions", None), self.collect()[0].effective_cfgs)
        for invalid in (None, 1, "false"):
            with self.subTest(invalid=invalid):
                artifact["profile"]["debug_assertions"] = invalid
                with self.assertRaisesRegex(Refusal, "unsupported Cargo profile") as error:
                    self.collect()
                self.assertEqual(error.exception.code, "INV-COMPILER")
        artifact["profile"]["debug_assertions"] = False
        library, _ = self.collect()
        self.assertNotIn(("debug_assertions", None), library.effective_cfgs)
        self.assertIn("debug-assertions=no", library.compiler_args)
        self.assertIn("overflow-checks=yes", library.compiler_args)

    def test_refuses_unreplayable_or_incomplete_rustflags(self):
        for flags in (["-C", "debug-assertions=no"], ["--cfg"], ["--cfg", "--emit=link"],
                      ["--check-cfg="], ["--check-cfg"], ["--check-cfg", "--emit=link"]):
            with self.subTest(flags=flags):
                self.set_library_rustflags(flags)
                with self.assertRaisesRegex(Refusal, "unsupported Cargo rustflags") as error:
                    self.collect()
                self.assertEqual(error.exception.code, "INV-COMPILER")

    def test_refuses_when_only_the_host_unit_is_available(self):
        self.messages = [message for message in self.messages if str(self.normal) not in message.get("filenames", [])]
        with self.assertRaisesRegex(Refusal, "target caller dependency alias payload") as error:
            self.collect()
        self.assertEqual(error.exception.code, "BUILD-FAILED")

    def test_refuses_two_reported_units_with_the_same_dependency_fingerprint(self):
        self.artifact("serde", "serde", "lib", self.cross, "duplicate", 3, "libserde-copy.rlib")
        with self.assertRaisesRegex(Refusal, "target caller dependency alias payload") as error:
            self.collect()
        self.assertEqual(error.exception.code, "BUILD-FAILED")

    def test_refuses_a_promoted_binary_without_its_current_build_mapping(self):
        self.trace = ""
        with self.assertRaisesRegex(Refusal, "expected one Cargo fingerprint for target driver") as error:
            self.collect()
        self.assertEqual(error.exception.code, "BUILD-FAILED")

    def configure_import(self):
        self.workspace_dependencies[self.package("serde")["id"]] = []
        ordinary = self.workspace / "serde/src/serde.rs"
        ordinary.parent.mkdir(parents=True)
        ordinary.write_text('// verus_keep_ghost\npub const MARK: &str = "verus_keep_ghost";\n')
        output = self.artifact("tint-sheet", "tint_lib", "rlib", self.cross, "proof", 5, "libtint_lib.rlib")
        package = self.package("tint-sheet")
        self.workspace_dependencies[package["id"]] = []
        artifact = self.messages[-1]
        artifact.update(manifest_path=package["manifest_path"], features=["glossy"])
        marker = output.parent.parent / "fingerprint/lib-tint_lib.json"
        data = json.loads(marker.read_text())
        data["features"] = '["glossy"]'
        marker.write_text(json.dumps(data))
        self.resolve_deps.append(self.edge("tint", "tint-sheet"))
        marker = self.lib.parent.parent / "fingerprint/lib-caller.json"
        data = json.loads(marker.read_text())
        data["deps"].append([0, "tint", False, 5])
        marker.write_text(json.dumps(data))
        self.registration = self.workspace / "caller/formal/imports.json"
        self.registration.parent.mkdir(parents=True)
        self.entry = dict(caller="caller", caller_kind="lib", alias="tint", package="tint-sheet",
                          version="0.1.0", library="tint_lib", crate_types=["rlib"], features=["glossy"])
        return output

    def register(self, *entries):
        self.registration.write_text(json.dumps({"schema": 1, "imports": entries}))

    def test_replaces_only_a_declared_library_for_the_declaring_targets_verifier(self):
        output = self.configure_import()
        caller, binary = self.collect()
        self.assertEqual(caller.proof_dependencies, {})
        self.assertEqual(binary.proof_dependencies, {})

        self.register(self.entry)
        caller, binary = self.collect()
        self.assertEqual(binary.proof_dependencies, {})
        self.assertEqual(list(caller.proof_dependencies), ["tint"])
        dependency = caller.proof_dependencies["tint"]
        self.assertEqual((dependency.output, dependency.features), (output, ("glossy",)))
        self.assertEqual(caller.platform, self.target)
        self.assertEqual(dependency.target.platform, caller.platform)
        normal = caller.compiler_args
        library, vir = self.workspace / "libtint_lib.rlib", self.workspace / "product.vir"
        with patch("proof_engine.verified_export", return_value=(library, vir)) as export, proof_inputs(caller) as replay:
            export.assert_called_once()
            self.assertIn(f"tint={library}", replay.compiler_args)
            self.assertIn(f"tint_lib={vir}", replay.compiler_args)
            self.assertIn(f"payload={self.normal}", replay.compiler_args)
            self.assertEqual(caller.compiler_args, normal)
        self.assertIn(f"tint={output}", caller.compiler_args)

    def transitive_target(self):
        original = self.configure_import()
        self.register(self.entry)
        bridge, _ = self.collect()
        bridge_dir = self.workspace / "caller"
        bridge.args.extend(("-L", f"dependency={bridge_dir}"))
        sink = Target("sink", "lib", "src/lib.rs", "2021", [
            "--target", self.target, "--extern", f"bridge={self.lib}", "--extern", f"ordinary={original}",
        ], proof_dependencies={
            "bridge": ProofDependency(self.member["id"], bridge_dir, self.lib, 1, (), bridge),
        })
        return sink, bridge, original

    @staticmethod
    def write_export(dependency, work, replay):
        library = work / f"lib{dependency.target.name}.rlib"
        vir = work / "product.vir"
        library.touch()
        vir.touch()
        return library, vir

    def test_keeps_both_verified_library_paths_live_for_two_hop_replay(self):
        sink, bridge, original = self.transitive_target()
        producer = bridge.proof_dependencies["tint"]
        with patch("proof_engine.verified_export", side_effect=self.write_export) as export:
            with proof_inputs(sink) as replay:
                (upstream, leaf_dir, _), (middle, bridge_dir, bridge_replay) = [
                    call.args for call in export.call_args_list
                ]
                self.assertIs(upstream, producer)
                self.assertIs(middle.target, bridge)
                leaf_library = leaf_dir / "libtint_lib.rlib"
                bridge_library = bridge_dir / "libcaller.rlib"
                self.assertTrue(leaf_library.is_file())
                self.assertTrue(bridge_library.is_file())
                self.assertIn(f"tint={leaf_library}", bridge_replay.args)
                self.assertIn(f"dependency={leaf_dir}", bridge_replay.args)
                self.assertIn(f"bridge={bridge_library}", replay.args)
                search_dirs = [arg for flag, arg in zip(replay.args, replay.args[1:]) if flag == "-L"]
                self.assertCountEqual(search_dirs, [f"dependency={leaf_dir}", f"dependency={bridge_dir}"])
            self.assertFalse(leaf_dir.exists())
            self.assertFalse(bridge_dir.exists())
        self.assertIn(f"bridge={self.lib}", sink.args)
        self.assertIn(f"tint={original}", bridge.args)

    def test_transitive_path_does_not_grant_an_extern_or_proof_import(self):
        sink, _, ordinary = self.transitive_target()
        with patch("proof_engine.verified_export", side_effect=self.write_export):
            with proof_inputs(sink) as replay:
                externs = dict(arg.split("=", 1) for flag, arg in zip(replay.args, replay.args[1:])
                               if flag == "--extern")
                imports = dict(arg.split("=", 1) for flag, arg in zip(replay.args, replay.args[1:])
                               if flag == "--import")
                self.assertEqual(set(externs), {"bridge", "ordinary"})
                self.assertEqual(externs["ordinary"], str(ordinary))
                self.assertEqual(set(imports), {"caller"})

    def test_refuses_the_wrong_cargo_unit_at_the_nested_edge(self):
        sink, bridge, original = self.transitive_target()
        marker = original.parent.parent / "fingerprint/lib-tint_lib"
        marker.write_text("0600000000000000")
        with patch("proof_engine.verified_export") as export:
            with self.assertRaisesRegex(Refusal, "mismatched Cargo unit for dependency alias tint") as error:
                with proof_inputs(sink):
                    self.fail("A mismatched nested proof input reached the verifier")
            self.assertEqual(error.exception.code, "BUILD-FAILED")
            export.assert_not_called()
        self.assertIn(f"tint={original}", bridge.args)

    def test_refuses_a_declaration_that_disagrees_with_the_cargo_unit(self):
        self.configure_import()
        for key, value in (("alias", "unknown"), ("package", "other"), ("version", "1.0.0"),
                           ("library", "other"), ("crate_types", ["lib"]), ("features", []),
                           ("caller", "driver"), ("caller_kind", "bin")):
            with self.subTest(key=key):
                override = {"caller": "driver", "caller_kind": "bin"} if key in {"caller", "caller_kind"} else {}
                self.register(self.entry | override | {key: value})
                with self.assertRaises(Refusal) as error:
                    self.collect()
                self.assertEqual(error.exception.code, "BUILD-FAILED")

    def test_refuses_missing_identity_duplicate_alias_and_arbitrary_path_fields(self):
        self.configure_import()
        incomplete = {key: value for key, value in self.entry.items() if key != "version"}
        for entries in ((incomplete,), (self.entry, self.entry), (self.entry | {"path": "other.rs"},)):
            with self.subTest(entries=entries):
                self.register(*entries)
                with self.assertRaises(Refusal) as error:
                    self.collect()
                self.assertEqual(error.exception.code, "INPUT-FORMAT")

    def test_refuses_an_import_replay_from_a_different_platform(self):
        self.configure_import()
        self.register(self.entry)
        caller, _ = self.collect()
        producer = caller.proof_dependencies["tint"].target
        producer.args[producer.args.index("--target") + 1] = "aarch64-apple-darwin"
        with patch("proof_engine.verified_export") as export:
            with self.assertRaisesRegex(Refusal, "target platform differs"):
                with proof_inputs(caller):
                    self.fail("A mismatched proof input reached the verifier")
            export.assert_not_called()
