"""Exercise exact Cargo dependency unit selection and failure handling."""

import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from cargo_inputs import build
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
        self.messages.append({"reason": "compiler-artifact", "package_id": package["id"],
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
        metadata = {"packages": list(self.packages.values()), "workspace_members": [self.member["id"]],
                    "workspace_root": str(self.workspace), "build_directory": str(self.build_dir),
                    "resolve": {"nodes": [{"id": self.member["id"], "deps": self.resolve_deps}]}}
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
