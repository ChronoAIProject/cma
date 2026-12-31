#!/usr/bin/env python3
"""Run the exact product's Verus proofs independently of qualification."""

import argparse
from collections import Counter
from contextlib import ExitStack, contextmanager
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("crate")
    parser.add_argument("output_directory", nargs="?", type=Path)
    parser.add_argument("--source", default="c08b950b631c1ee9d34b2eb72b254500616cccfe")
    parser.add_argument("--checker", default="1de8afd7c72379532350975545a1926fa2f481e9")
    parser.add_argument("--result", type=Path)
    parser.add_argument("--inventory-receipt", type=Path)
    parser.add_argument("--shard", type=int, default=0)
    parser.add_argument("--shards", type=int, default=1)
    parser.add_argument("--control-list", type=Path)
    return parser.parse_args()


def git(root, *args):
    return subprocess.check_output(["git", "--no-replace-objects", "-C", str(root), *args], text=True).strip()


def qualified_source(root, args):
    skill = ".agents/skills/verify"
    if git(root, "rev-parse", "HEAD") != args.source:
        raise ValueError("HEAD must be the exact requested product commit")
    git(root, "diff", "--exit-code", args.source, "--", ".", f":(exclude){skill}")
    git(root, "diff", "--exit-code", args.checker, "--", skill)
    if git(root, "ls-files", "--others", "--exclude-standard"):
        raise ValueError("Use the disposable product checkout with the frozen Verify overlay")
    return git(root, "rev-parse", args.source + "^{tree}"), git(root, "rev-parse", f"{args.checker}:{skill}")


CMA_STANDALONE = {
    "sandbox/lifecycle_diagnostics/rules.rs": "lifecycle_diagnostics.rs",
    "store/retained_choice_warning/rules.rs": "retained_choice_warning.rs",
    "sandbox/live_agents/recovery/selection.rs": None,
}
CMA_CONSENT = {
    "approval_consent_policy": "agent_access/approval_consent_policy.rs",
    "consent_chain": "store/agent_access_requests/consent_chain.rs",
    "custody_policy": "store/outbox_debts/worker/custody_policy.rs",
    "expiry_policy": "store/outbox_debts/worker/expiry_policy.rs",
}
CMA_MAINTENANCE = {
    "agent_manager/takeover/startup_rules.rs",
    "sandbox/agent_worker/startup_support/settings_rules.rs",
    "sandbox/credential/maintenance_rules.rs",
    "store/work_schema/credential_maintenance/renewal/wake_revision_rules.rs",
}
CMA_CONTROL_CLIENTS = {
    "blocked_decisions.rs": (set(CMA_CONSENT.values()), 13),
    "maintenance_decisions.rs": (CMA_MAINTENANCE, 5),
    "retained_choice_warning.rs": ({"store/retained_choice_warning/rules.rs"}, 4),
}
CMA_FLAGS = ["--edition", "2021", "--crate-type", "lib", "--num-threads", "1", "--triggers-mode", "silent"]
CMA_FEATURE = "#![feature(proc_macro_hygiene)]\n"


def cma_spec(path):
    return path.removesuffix(".rs") + "_spec.rs"


def cma_enum(package, path, name):
    # Use the original enum declaration and its Verus annotation in the small proof root.
    source = (package / path).read_text()
    end = source.index(f"pub enum {name}")
    start = source.rindex("#[cfg_attr(verus_keep_ghost, verus_verify)]", 0, end)
    return source[start:source.index("\n}", end) + 2] + "\n"


def cma_export(name, root):
    return ["--crate-name", name, "--compile", "--export", f"{name}.vir", root]


def cma_import(name):
    return ["--extern", f"{name}=lib{name}.rlib", "--import", f"{name}={name}.vir"]


def cma_copy(crate, work, paths):
    for path in paths:
        origin = crate / path
        if not origin.is_file() or origin.resolve() != origin:
            raise ValueError(f"Invalid CMA scoped input: {path}")
        destination = work / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(origin, destination)


def cma_registrations(crate, planned, with_controls):
    expected_clients = {name for name in CMA_STANDALONE.values() if name}
    if with_controls:
        expected_clients.update(CMA_CONTROL_CLIENTS)
    client_dir = crate / "formal/client"
    actual = {path.relative_to(client_dir).as_posix() for path in client_dir.rglob("*.rs")}
    if actual != expected_clients:
        raise ValueError(f"CMA client registration changed: {sorted(actual ^ expected_clients)}")
    if not with_controls:
        return {}
    rows = {}
    for row in (crate / "formal/obligations.tsv").read_text().splitlines()[1:]:
        function, *_, key = row.split("\t")
        rows.setdefault(key, []).append(function.rsplit("::", 1)[-1])
    registrations = {}
    expected_controls = set()
    for client, (_, count) in CMA_CONTROL_CLIENTS.items():
        claims = assertions(crate / "formal/client" / client)
        if len(claims) != count:
            raise ValueError(f"CMA client {client} has {len(claims)} controls, expected {count} pairs")
        for key, claim in claims.items():
            if claim.scope != "function" or len(rows.get(key, [])) != 1:
                raise ValueError(f"CMA control {key} needs exactly one function registration")
            for kind in ("body", "definition"):
                control = f"negative/{key}-{kind}.patch"
                if control in expected_controls:
                    raise ValueError(f"Duplicate CMA control: {control}")
                expected_controls.add(control)
        registrations[client] = {key: (claim, rows[key][0]) for key, claim in claims.items()}
    if expected_controls != set(planned):
        raise ValueError(f"CMA control registration changed: {sorted(expected_controls ^ set(planned))}")
    return registrations


def cma_control(work, patch, kind, claim, function, allowed, client, source_prefix):
    header = re.fullmatch(r"--- a/src/([^\n]+)\n", patch.read_text().splitlines(keepends=True)[0])
    if not header or header[1] not in allowed:
        raise ValueError(f"{patch.name} is outside its registered CMA scope")
    path = work / "src" / header[1]
    original = path.read_text()
    lines = original.splitlines()
    symbol = function if kind == "body" else claim.predicate
    start, = (index for index, line in enumerate(lines)
              if re.match(rf"^(?:pub.*? )?(?:open spec )?fn {re.escape(symbol)}(?:\(|<)", line))
    opening = next(index for index in range(start, len(lines)) if lines[index].endswith("{"))
    closing = lines.index("}", opening + 1)
    changed = mutate(patch, original, header[1], {(opening + 2, closing)})
    if kind == "body":
        site, = (index for index, line in enumerate(lines, 1)
                 if f"ensures {claim.predicate}(" in line)
        expected = "postcondition not satisfied", {(f"{source_prefix}/{header[1]}", site)}
    else:
        expected = "assertion failed", {(client, claim.line)}
    return path, original, changed, expected


class Replay:
    def __init__(self, checkout, args):
        self.checkout = checkout
        self.args = args
        self.producers = []
        self.clients = []
        self.controls = []
        self.failures = []
        self.planned_controls = []
        self.registered = []
        self.dependencies = []
        self.source_modules = []
        self.linked_clients = []

    @contextmanager
    def stage(self, kind, subject):
        try:
            yield
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            finding = {"stage": kind, "subject": subject, "error": str(error)}
            self.failures.append(finding)
            print(json.dumps(finding), flush=True)

    def producer(self, crate, target, work, *, dependency=False):
        vir_log = work / "vir"
        params = [*target.compiler_args, target.root, "--log", "vir", "--log-dir", str(vir_log)]
        if target.kind == "lib":
            params += ["--export", str(work / "product.vir"), "--compile", "--out-dir", str(work)]
        result = engine.run(crate, params, extra_env=target.env)
        entry = {"package": target.env["CARGO_PKG_NAME"], "target": target.name,
                 "verification_results": result["verification-results"]}
        (self.dependencies if dependency else self.producers).append(entry)
        print("producer", json.dumps(entry), flush=True)
        return vir_log / "crate.vir", result

    def export(self, dependency, work, target):
        self.producer(dependency.crate, target, work, dependency=True)
        library, vir = work / f"lib{target.name}.rlib", work / "product.vir"
        if not all(path.is_file() and path.stat().st_size for path in (library, vir)):
            raise ValueError(f"Missing verified export for {target.name}")
        return library, vir

    def client(self, crate, target, work, source, claims=()):
        params = ["--crate-type", "lib", "--edition", target.edition, "--crate-name", "formal_consumer",
                  *target.args]
        if target.kind == "lib":
            params += ["--extern", f"{target.name}={work / f'lib{target.name}.rlib'}",
                       "--import", f"{target.name}={work / 'product.vir'}"]
        result = engine.run(crate, [*params, str(source.relative_to(crate))], extra_env=target.env)
        missing = set(claims) - success_names(result)
        if missing:
            raise ValueError(f"Missing independent client checks: {sorted(missing)}")
        entry = {"file": str(source.relative_to(crate)), "target": target.name,
                 "verification_results": result["verification-results"]}
        self.clients.append(entry)
        print("client", json.dumps(entry), flush=True)

    def run_cma(self, crate):
        with_controls = bool(self.planned_controls)
        registrations = cma_registrations(crate, self.planned_controls, with_controls)
        paths = set(CMA_STANDALONE)
        if with_controls:
            paths.update(CMA_CONSENT.values())
            paths.update(CMA_MAINTENANCE)
        covered = {f"api/crates/cma/src/{path}" for path in paths}
        selected = set(git(self.checkout.root, "grep", "-l", "-e", "verus_spec", self.args.source,
                           "--", "api/crates/cma/src").splitlines())
        selected = {row.split(":", 1)[1] for row in selected}
        if selected != covered:
            raise ValueError(f"CMA producer registration changed: {sorted(selected ^ covered)}")
        self.source_modules = sorted(covered)
        for path, client_name in CMA_STANDALONE.items():
            with TemporaryDirectory() as directory:
                work = Path(directory)
                with self.stage("rule modules", path):
                    client = f"formal/client/{client_name}" if client_name else None
                    files = [f"src/{path}", f"src/{cma_spec(path)}"]
                    cma_copy(crate, work, [*files, *([client] if client else [])])
                    (work / "producer.rs").write_text(CMA_FEATURE + f'#[path = "src/{path}"]\nmod rules;\n')
                    producer = ["--crate-name", "standalone_producer", "producer.rs"]
                    consumer = ["--crate-name", "standalone_client", client] if client else None
                    self.cma_replay(crate, work, f"src/{path}", producer, consumer,
                                    registrations.get(client_name, {}), {path})
        if with_controls:
            with self.stage("rule modules", "consent and custody"):
                self.cma_consent(crate, registrations["blocked_decisions.rs"])
            with self.stage("rule modules", "maintenance"):
                self.cma_maintenance(crate, registrations["maintenance_decisions.rs"])

    def cma_replay(self, crate, work, subject, producer, consumer, claims, paths, linked=None, *,
                   definition_export=(), source_prefix="src"):
        positive = engine.run(work, [*CMA_FLAGS, *producer])
        entry = {"file": subject, "target": "scoped_producer",
                 "verification_results": positive["verification-results"]}
        if not consumer:
            entry["embedded_client"] = "sandbox/live_agents/recovery/selection_spec.rs"
        self.producers.append(entry)
        print("producer", json.dumps(entry), flush=True)
        if not consumer:
            return
        client = consumer[-1]
        result = engine.run(work, [*CMA_FLAGS, *consumer])
        entry = {"file": client, "target": "scoped_client",
                 "verification_results": result["verification-results"]}
        self.clients.append(entry)
        print("client", json.dumps(entry), flush=True)
        if linked:
            result = engine.run(work, [*CMA_FLAGS, *linked])
            entry = {"file": client, "verification_results": result["verification-results"]}
            self.linked_clients.append(entry)
            print("linked", json.dumps(entry), flush=True)
        specs = {cma_spec(path) for path in paths}
        for key, (claim, function) in claims.items():
            for kind in ("body", "definition"):
                rel = f"negative/{key}-{kind}.patch"
                with self.stage("control", rel):
                    path, original, changed, expected = cma_control(
                        work, crate / "formal" / rel, kind, claim, function,
                        paths if kind == "body" else specs, client, source_prefix,
                    )
                    path.write_text(changed)
                    try:
                        if kind == "body":
                            engine.run(work, [*CMA_FLAGS, *producer], expected)
                        else:
                            if "--export" in producer:
                                # Import the mutated contract into the independent client.
                                # The body may already reject that contract, which is not
                                # evidence that the registered client assertion rejects it.
                                engine.run(work, [*CMA_FLAGS, *definition_export, *producer],
                                           inspect=bool(definition_export))
                            engine.run(work, [*CMA_FLAGS, *consumer], expected)
                    finally:
                        path.write_text(original)
                    self.controls.append(rel)
                    print("control refused", rel, sorted(expected[1]), flush=True)
        if claims:
            engine.run(work, [*CMA_FLAGS, *producer])
            engine.run(work, [*CMA_FLAGS, *consumer])
            if linked:
                engine.run(work, [*CMA_FLAGS, *linked])

    def cma_consent(self, crate, claims):
        client = "formal/client/blocked_decisions.rs"
        paths = set(CMA_CONSENT.values())
        with TemporaryDirectory(prefix="cma-consent-") as directory:
            work = Path(directory)
            cma_copy(crate, work, [client, *(f"src/{path}" for path in paths | {cma_spec(p) for p in paths})])
            types = (
                ("cma-types/src/resource_access/context.rs", "CredentialSource", "resource_access"),
                ("cma-types/src/operation_keys.rs", "OutboxStatus", "status"),
                ("cma-kit-mongo/src/transactions/rules.rs", "CommitResolution", "transactions"),
            )
            for path, name, module in types:
                (work / f"{module}.rs").write_text("use vstd::prelude::*;\nuse std::time::SystemTime;\n"
                                                  + cma_enum(crate.parent, path, name))
            root = CMA_FEATURE + (
                "extern crate self as layer2_core;\nextern crate self as cma_kit_mongo;\n"
                "pub mod resource_access;\npub mod transactions;\nmod status;\npub use status::OutboxStatus;\n"
            )
            for name, path in CMA_CONSENT.items():
                root += f'#[path = "src/{path}"] pub mod {name};\n'
            (work / "consent.rs").write_text(root)
            (work / "linked.rs").write_text(
                root + f'extern crate self as cma;\n#[path = "{client}"]\nmod client;\n')
            consumer = ["--crate-name", "policy_client", "-L", "dependency=.", *cma_import("cma"), client]
            self.cma_replay(crate, work, "consent and custody", cma_export("cma", "consent.rs"),
                            consumer, claims, paths, ["linked.rs"], definition_export=["--no-verify"])

    def cma_maintenance(self, crate, claims):
        producer = "formal/maintenance_producer.rs"
        client = "formal/client/maintenance_decisions.rs"
        with TemporaryDirectory(prefix="cma-maintenance-") as directory:
            work = Path(directory)
            domain = "cma-sandbox-domain/src"
            ghost_import = "#[cfg(verus_keep_ghost)]\nuse vstd::prelude::*;\n"
            phase = cma_enum(crate.parent, f"{domain}/execution_phase.rs", "OpExecPhase")
            kind = cma_enum(crate.parent, f"{domain}/lease.rs", "MajorOpKind")
            (work / "domain.rs").write_text(
                ghost_import + phase + "pub mod lease {\npub use crate::OpExecPhase;\n"
                + ghost_import + kind + "}\n")
            engine.run(work, [*CMA_FLAGS, *cma_export("cma_sandbox_domain", "domain.rs")])
            dependency = cma_import("cma_sandbox_domain")
            facade = crate.parent / "layer2-core/src/sandbox/lifecycle/mod.rs"
            if "pub use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};" not in facade.read_text():
                raise ValueError("CMA maintenance lifecycle re-export changed")
            (work / "layer2.rs").write_text("pub mod sandbox { pub mod lifecycle {"
                                            "pub use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase}; } }\n")
            engine.run(work, [*CMA_FLAGS, *dependency, *cma_export("layer2_core", "layer2.rs")])
            ops = crate.parent / "cma-sandbox-ops"
            cma_copy(ops / "src", work, ["revive_acquisition.rs", "revive_acquisition_spec.rs"])
            (work / "ops.rs").write_text(CMA_FEATURE + "pub mod revive_acquisition;\n")
            engine.run(work, [*CMA_FLAGS, *dependency, *cma_export("cma_sandbox_ops", "ops.rs")])
            dependencies = ["-L", "dependency=.", *dependency, *cma_import("layer2_core"),
                            *cma_import("cma_sandbox_ops")]
            paths = CMA_MAINTENANCE
            cma_copy(crate, work, [producer, client, *(f"src/{path}" for path in paths | {cma_spec(p) for p in paths})])
            linked = (work / producer).with_name("maintenance_linked.rs")
            linked.write_text((work / producer).read_text() + '\nextern crate self as maintenance_producer;\n'
                              '#[path = "client/maintenance_decisions.rs"]\nmod independent;\n')
            self.cma_replay(
                crate, work, producer, [*dependencies, *cma_export("maintenance_producer", producer)],
                [*dependencies, *cma_import("maintenance_producer"), client], claims, paths,
                [*dependencies, str(linked.relative_to(work))], source_prefix="formal/../src",
            )

    def run(self):
        with self.checkout.activated():
            packages = self.checkout.metadata()
            package = packages[self.args.crate]
            crate = Path(package["manifest_path"]).parent
            declared_patches = sorted(str(path.relative_to(crate / "formal"))
                                      for path in (crate / "formal").rglob("*.patch"))
            self.registered = declared_patches
            if not 0 <= self.args.shard < self.args.shards:
                raise ValueError("Invalid shard")
            selected = declared_patches
            if self.args.control_list:
                if self.args.crate != "cma-core-store":
                    raise ValueError("The shared-control split applies only to Core Store")
                selected = self.args.control_list.read_text().splitlines()
                if not selected or selected != sorted(set(selected)):
                    raise ValueError("The control list must be sorted, distinct and nonempty")
                if set(selected) - set(declared_patches):
                    raise ValueError("The control list contains unregistered patch paths")
            self.planned_controls = selected[self.args.shard::self.args.shards]
            if self.args.crate == "cma":
                self.run_cma(crate)
                return
            targets = cargo_inputs.build(package, self.checkout.api, self.checkout.api)
            if not targets:
                raise ValueError("No Cargo product target")
            for target in targets:
                with ExitStack() as stack, self.stage("producer", target.name):
                    replay, _ = engine.prepare_proof_inputs(target, stack, diagnostic_export=self.export)
                    work = Path(stack.enter_context(TemporaryDirectory()))
                    vir, positive = self.producer(crate, replay, work)
                    client_dir = crate / "formal/client"
                    client_root = client_dir / "client.rs"
                    with self.stage("client", target.name):
                        if client_root.is_file():
                            claims = assertions(client_dir)
                            self.client(crate, replay, work, client_root,
                                        (claim.client for claim in claims.values()))
                        else:
                            for client in sorted(client_dir.glob("*.rs")):
                                with self.stage("client", client.name):
                                    if client.name != "open.rs":
                                        self.client(crate, replay, work, client)
                    if client_root.is_file() and self.args.shard == 0:
                        with self.stage("linked", target.name), linked_client(crate, replay):
                            result = engine.run(crate, [*replay.compiler_args, replay.root], extra_env=replay.env)
                            entry = {"target": target.name, "verification_results": result["verification-results"]}
                            self.linked_clients.append(entry)
                            print("linked", json.dumps(entry), flush=True)
                    if self.planned_controls:
                        with self.stage("controls", target.name):
                            run_registered(self, crate, replay, vir)


def paths_from_vir(crate, target, log):
    """Bind controls to local compiled Verus items without building an inventory."""
    from inventory import (VIR_FUNCTION_RECORD, VIR_SPAN, VIR_FUNCTION, spec_identity,
                           vir_fields, vir_items, vir_list, vir_claim, vir_closure_claims)
    functions, specs = [], []
    for record in vir_items(log):
        head = VIR_FUNCTION_RECORD.match(record)
        if not head:
            continue
        path = VIR_SPAN.fullmatch(head[1])
        if not path or not path["file"].startswith("src/"):
            continue
        fields = vir_fields(vir_list(vir_list(record)[2])[1:])
        declaration = VIR_FUNCTION.fullmatch(fields.get(":name", ""))
        if not declaration or not declaration[1].startswith(target.name + "::"):
            continue
        name = spec_identity(declaration[1])
        parts = vir_list(fields.get(":body", "None"))
        body = VIR_SPAN.fullmatch(parts[1]) if len(parts) >= 3 and parts[0] == "@@" else None
        if not body or body["file"] != path["file"] or not body["end_line"]:
            continue
        first, last = int(body["line"]), int(body["end_line"])
        bounds = (first, last) if first == last else (first + 1, last - 1)
        rel = path["file"].removeprefix("src/")
        if fields.get(":mode") == "Spec":
            specs.append((name, rel, bounds))
            continue
        if fields.get(":mode") != "Exec":
            continue
        ensures = vir_list(fields.get(":ensure", ""))
        calls = vir_list(ensures[1]) if len(ensures) == 3 and ensures[0] == "tuple" else []
        predicate, line = "", None
        if calls:
            try:
                predicate, statement = vir_claim(calls[0], target.name, name,
                                                 returns=fields.get(":outer_ret", "None"))
                if statement["file"] == path["file"]:
                    line = int(statement["line"])
            except Refusal:
                pass
        nested = {}
        if "NonSpecClosure" in fields["body"]:
            lines = (crate / path["file"]).read_text().rstrip("\n").split("\n")
            offsets = [0]
            for text in lines:
                offsets.append(offsets[-1] + len(text.encode()) + 1)
            nested = vir_closure_claims(fields["body"], path["file"], target.name, name, lines, offsets)
        functions.append((name, predicate, rel, bounds, line, nested))
    return functions, specs


def select_specs(specs, predicate):
    return [entry for entry in specs if entry[0] == predicate
            or ("::" not in predicate and entry[0].rsplit("::", 1)[-1] == predicate)]


def control_site(crate, patch, claim, functions, specs):
    with patch.open() as source:
        header = re.fullmatch(r"--- a/src/([^\n]+)\n", source.readline())
    if not header:
        raise ValueError(f"Invalid patch header for {patch.name}")
    filename = header[1]
    path = crate / "src" / filename
    if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(crate / "src"):
        raise ValueError(f"Control source is outside the product: {filename}")
    predicate = claim.predicate
    if patch.name.endswith("-definition.patch"):
        candidates = select_specs(specs, predicate)
        if len(candidates) != 1 or candidates[0][1] != filename:
            raise ValueError(f"Cannot bind specification {predicate} uniquely: {candidates}")
        return path, filename, {candidates[0][2]}, ("assertion failed", {(f"src/{claim.file}", claim.line)})
    if claim.scope == "closure":
        candidates = [(nested[predicate][0], (nested[predicate][1] + 1, nested[predicate][2] - 1))
                      for name, _, rel, _, _, nested in functions
                      if rel == filename and name == claim.owner and predicate in nested]
        message = "unable to prove post-condition of closure"
    else:
        candidates = [(line, bounds) for _, key, rel, bounds, line, _ in functions
                      if rel == filename and line is not None and
                      (key == predicate or ("::" not in predicate and key.rsplit("::", 1)[-1] == predicate))]
        message = "postcondition not satisfied"
    if not candidates:
        raise ValueError(f"Cannot bind a checked postcondition to {predicate} in {filename}")
    sites = {(f"src/{filename}", line) for line, _ in candidates}
    return path, filename, {bounds for _, bounds in candidates}, (message, sites)


@contextmanager
def linked_client(crate, target):
    root = crate / target.root
    original = root.read_bytes()
    directory = crate / "formal/client"
    added = []
    try:
        for client in sorted(directory.rglob("*.rs")):
            if client.name == "open.rs":
                continue
            destination = root.parent / client.relative_to(directory)
            if destination.exists():
                raise ValueError(f"Linked client collides with product source: {destination}")
            destination.parent.mkdir(parents=True, exist_ok=True)
            added.append(destination)
            shutil.copyfile(client, destination)
        alias = f"extern crate self as {target.name};\n" if target.kind == "lib" else ""
        root.write_bytes(original + f'\n{alias}#[path = "client.rs"]\nmod client;\n'.encode())
        yield
    finally:
        root.write_bytes(original)
        for path in reversed(added):
            path.unlink(missing_ok=True)


def run_registered(replay, crate, target, vir):
    if Path(target.root).parent != Path("src"):
        raise ValueError(f"Unsupported standalone control target root: {target.root}")
    functions, specs = paths_from_vir(crate, target, vir.read_text())
    claims = assertions(crate / "formal/client")
    for rel in replay.planned_controls:
        with replay.stage("control", rel):
            patch = crate / "formal" / rel
            key, separator, kind = patch.stem.rpartition("-")
            if not separator or kind not in {"body", "definition"} or key not in claims:
                raise ValueError(f"No exact client registration for {rel}")
            path, filename, ranges, expected = control_site(crate, patch, claims[key], functions, specs)
            original = path.read_bytes()
            changed = mutate(patch, path.read_text(), filename, ranges)
            try:
                path.write_text(changed)
                if kind == "definition":
                    with linked_client(crate, target):
                        engine.run(crate, [*target.compiler_args, target.root], expected, extra_env=target.env)
                else:
                    engine.run(crate, [*target.compiler_args, target.root], expected, extra_env=target.env)
            finally:
                path.write_bytes(original)
            replay.controls.append(rel)
            print("control refused", rel, flush=True)


def main():
    args = parse_args()
    if args.result is None:
        if args.output_directory is None:
            raise ValueError("Provide an output directory or --result")
        args.result = args.output_directory.resolve() / "result.json"
    args.result = args.result.resolve()
    args.result.parent.mkdir(parents=True, exist_ok=True)
    root = Path(git(Path.cwd(), "rev-parse", "--show-toplevel"))
    source_tree, checker_tree = qualified_source(root, args)
    sys.path.insert(0, str(root / ".agents/skills/verify/lib"))
    global engine, cargo_inputs, assertions, mutate, success_names, Refusal
    import proof_engine as engine
    import cargo_inputs
    from audit import success_names
    from controls import assertions, mutate
    from refusals import Refusal
    from context import Checkout

    inventory = {"status": "not-run", "ordinary_qualification": "unchanged"}
    if args.inventory_receipt:
        prior = json.loads(args.inventory_receipt.read_text())
        if prior["crate"] != args.crate or prior["source"] != args.source:
            raise ValueError("Inventory receipt is from a different source or crate")
        inventory["ordinary_qualification"] = prior["inventory"]["status"]
        inventory["refusal_counts"] = dict(Counter(row["code"] for row in prior["inventory"]["refusals"]))
    replay = Replay(Checkout(root / ".agents/skills/verify"), args)
    with replay.stage("setup", args.crate):
        replay.run()
    qualified_source(root, args)
    pending = sorted(set(replay.planned_controls) - set(replay.controls))
    verdict = "failed" if replay.failures or pending or not replay.producers or not replay.clients else "passed"
    data = {
        "mode": "standalone-verus-diagnostic", "acceptance_receipt": False, "status": verdict,
        "source": args.source, "source_tree": source_tree, "crate": args.crate,
        "checker": args.checker, "checker_tree": checker_tree, "inventory": inventory,
        "producers": replay.producers, "clients": replay.clients, "dependency_producers": replay.dependencies,
        "linked_clients": replay.linked_clients, "shard": args.shard, "shards": args.shards,
        "crate_controls": len(replay.registered),
        "registered_controls": len(replay.planned_controls), "controls_refused": replay.controls,
        "controls_without_refusal": pending, "failures": replay.failures,
    }
    if args.crate == "cma":
        data.update(replay_scope="registered-rule-modules", source_modules=replay.source_modules,
                    linked_clients=replay.linked_clients)
    args.result.write_text(json.dumps(data, indent=2) + "\n")
    return verdict != "passed"


if __name__ == "__main__":
    sys.exit(main())
