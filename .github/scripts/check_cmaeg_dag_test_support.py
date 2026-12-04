"""Synthetic manifests, explicit lock records, and report assertions for DAG tests."""

import json
import tomllib
import unittest

import check_cmaeg_dag as dag


SECTIONS = (
    "dependencies", "build-dependencies", "dev-dependencies",
    'target.\'cfg(target_os = "windows")\'.dependencies',
    'target.\'cfg(target_os = "linux")\'.build-dependencies',
    "target.wasm32-unknown-unknown.dev-dependencies",
    "build_dependencies", "dev_dependencies",
    'target.\'cfg(target_os = "linux")\'.build_dependencies',
    "target.wasm32-unknown-unknown.dev_dependencies",
)

REGISTRY = "registry+https://example.invalid/index"


class World:
    def __init__(self):
        self.workspace = {"workspace": {"members": [], "resolver": "2",
                                       "package": {"version": "0.1.0"}}}
        self.documents = {}
        self.lock = {"version": 4, "package": []}

    def local(self, name, body="", deps=(), directory=None):
        directory = directory or name
        path = f"crates/{directory}/Cargo.toml"
        self.workspace["workspace"]["members"].append(f"crates/{directory}")
        self.documents[path] = tomllib.loads(f'[package]\nname = "{name}"\nversion = "0.1.0"\n' + body)
        self.package(name, deps, version="0.1.0", source=None)
        return self.documents[path]

    def package(self, name, deps=(), version="1.0.0", source=REGISTRY):
        package = {"name": name, "version": version, "dependencies": list(deps)}
        if source is not None:
            package["source"] = source
        self.lock["package"].append(package)
        return package

    def core(self, body=None):
        self.workspace["workspace"]["dependencies"] = {
            "utoipa": {"package": "meteroid-utoipa", "version": "1", "features": ["axum_extras"]}}
        self.package("meteroid-utoipa")
        return self.local("cmaeg-core", body or '''
[features]
default = []
openapi = ["dep:utoipa"]
[dependencies]
utoipa = { workspace = true, optional = true }
''', ["meteroid-utoipa"])

    def model(self):
        return dag.Model(self.workspace, self.lock, self.documents)

    def forwarding_core(self, token="bridge/marker"):
        self.package("synthetic-bridge")
        self.package("meteroid-utoipa")
        return self.local("cmaeg-core", f'''
[features]
default = []
openapi = ["dep:utoipa"]
bridge = ["dep:bridge", "openapi"]
export = ["{token}"]
[dependencies]
bridge = {{ package = "synthetic-bridge", version = "1", optional = true }}
utoipa = {{ package = "meteroid-utoipa", version = "1", optional = true }}
''', ["synthetic-bridge", "meteroid-utoipa"])

    def check(self, **kwargs):
        return dag.check_documents(self.workspace, self.lock, self.documents, **kwargs)

    def write(self, root):
        def value(item):
            if isinstance(item, dict):
                return "{ " + ", ".join(f'{json.dumps(k)} = {value(v)}' for k, v in item.items()) + " }"
            if isinstance(item, list):
                return "[" + ", ".join(map(value, item)) + "]"
            return json.dumps(item)

        for path, document in {**self.documents, "Cargo.toml": self.workspace,
                               "Cargo.lock": self.lock}.items():
            destination = root / "api" / path
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_text("\n".join(f'{json.dumps(k)} = {value(v)}'
                                              for k, v in document.items()) + "\n")


class Assertions(unittest.TestCase):
    def assertPass(self, world, members=None):
        report = world.check()
        self.assertTrue(report.ok, report.diagnostics)
        if members is not None:
            self.assertEqual(report.members, tuple(sorted(members)))
        return report

    def assertCode(self, world, code, contains=""):
        report = world.check()
        matching = [d for d in report.diagnostics if d.code == code]
        self.assertTrue(matching, report.diagnostics)
        if contains:
            self.assertIn(contains, str(matching))
        return report
