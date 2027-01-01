"""Compare the candidate with a fixed Git tree, including both sides of moves."""
from dataclasses import dataclass, field
import difflib
from pathlib import Path
import re

from audit import BLOCKED, OPEN, WRAPPER, call_routes, local_calls
from cargo_inputs import IMPORTS, import_registrations
from controls import assertions


def read(path):
    return path.read_text() if path.is_file() else ""


def delegation_calls(functions, graph, caller, core):
    """Keep numbered calls from the wrapper through all its helper routes."""
    owners, route = call_routes(graph, caller, core)
    proof, other = [], []
    for owner in sorted(owners):
        for index, target in enumerate(graph.get(owner, ()), 1):
            if (owner, target) in route:
                proof.append((owner, target, index))
            else:
                if target is None:
                    name = functions[owner].outside_calls.get(index)
                    target = f"{name} (outside local graph)" if name else "<outside local graph>"
                other.append((owner, target, index))
    return (proof, other), any(functions[owner].unresolved_impl for owner in owners)


def delegation_source(fn, calls):
    if not fn:
        return ""
    source = fn.text
    if fn.expansion:
        source += "\n\nMacro invocation\n" + fn.expansion
    for heading, edges in zip(("Proof route", "Other calls"), calls):
        if edges:
            source += f"\n\n{heading}\n" + "\n".join(f"{a} -> {b} (call {i})" for a, b, i in edges)
    return source


REVIEW_CODES = {
    "acceptance": "RULE-ACCEPTANCE", "library boundary": "RULE-ACCEPTANCE",
    "boundary test removed": "RULE-BOUNDARY", "boundary": "RULE-BOUNDARY",
    "function removed": "RULE-REMOVED", "crate removed": "RULE-REMOVED", "suite coverage": "RULE-SUITE",
    "status": "RULE-CLASSIFICATION", "kind": "RULE-CLASSIFICATION", "new classification": "RULE-CLASSIFICATION",
    "unproved decision": "RULE-UNPROVED", "delegation": "RULE-UNPROVED",
    "client": "RULE-CONTROL", "control": "RULE-CONTROL",
}


@dataclass
class Review:
    entries: list = field(default_factory=list)

    def add(self, crate, function, kind, old, new, file, line=1):
        self.entries.append(dict(code=REVIEW_CODES.get(kind, "RULE-CHANGED"), crate=crate, function=function,
                                 kind=kind, old=old, new=new,
                                 file=str(file), line=line))

    def tests(self, package_name, file, old, ran):
        for name in sorted(old - ran):
            self.add(package_name, name, "boundary test removed", name, "", file)

    def imports(self, name, previous, current, previous_root, root):
        def declared(package):
            by_target = import_registrations(package) if package else {}
            return {(target, alias): entry for target, imports in by_target.items()
                    for alias, entry in imports.items()}

        def comparable(entry):
            if entry is None:
                return None
            return dict(entry, crate_types=sorted(entry["crate_types"]), features=sorted(entry["features"]))

        before, after = declared(previous), declared(current)
        for key in sorted(before.keys() | after.keys()):
            old, new = before.get(key), after.get(key)
            if comparable(old) == comparable(new):
                continue
            package, relative_to = (current, root) if new is not None else (previous, previous_root)
            file = (Path(package["manifest_path"]).parent / IMPORTS).relative_to(relative_to)
            self.add(name, "", "proof import", old, new, file)

    def compare(self, crate, previous, inv, original, rows, old_rows, *,
                package_name, root, previous_root, legacy_formal=None):
        """Collect review items independently of the negative-control selection."""
        prefix = crate.relative_to(root)
        old_prefix = previous.relative_to(previous_root) if previous else None
        old_clients = legacy_formal or (previous / "formal/client" if previous else None)

        def add_patch(name, relative):
            old_file = None
            if legacy_formal:
                old_file = legacy_formal / relative.parent / package_name / relative.name
            elif previous:
                old_file = previous / "formal" / relative
            new_file = crate / "formal" / relative
            left, right = read(old_file) if old_file is not None else "", read(new_file)
            if left == right:
                return False
            file = new_file.relative_to(root) if new_file.is_file() else old_file.relative_to(previous_root)
            self.add(package_name, name, "control", left, right, file)
            return True

        def compare_patches(name, *keys):
            changed = False
            for key in sorted(set(keys) - {""}):
                for relative in (f"negative/{key}-body.patch",
                                 f"negative/{key}-definition.patch",
                                 f"open/{key}.patch"):
                    changed = add_patch(name, Path(relative)) or changed
            return changed

        before = {r["function"]: r for r in old_rows}
        after = {r["function"]: r for r in rows}
        prior_graph = local_calls(original.functions)
        graph = local_calls(inv.functions)
        controls = set()

        def select_core(row):
            # Delegations share the proof owner's controls. Look up the full
            # identity in the current table, even for a former link. A removed
            # owner has no candidate controls and is reported separately.
            if row and row["status"] == WRAPPER:
                core = after.get(row["predicate"])
                if core and core["control"]:
                    controls.add(core["control"])

        if previous:
            for name in sorted(before.keys() - after.keys()):
                old = original.functions.get(name)
                file = (old.path if old else "") or "src/" + before[name]["file"]
                self.add(package_name, name, "function removed", before[name]["decision"], "",
                         old_prefix / file, old.start if old else 1)
                compare_patches(name, before[name]["control"])
                select_core(before[name])
        changed_specs = set()
        for name in sorted(inv.specs.keys() | original.specs.keys()):
            old, new = original.specs.get(name), inv.specs.get(name)
            left, right = old.text if old else "", new.text if new else ""
            if left != right:
                changed_specs.add(name)
                item = new or old
                file = (prefix if new else old_prefix) / (item.path or "src/" + item.file)
                self.add(package_name, name, "spec", left, right, file, item.start)
        for name, row in after.items():
            fn, old = inv.functions[name], original.functions.get(name)
            prior = before.get(name)
            file = prefix / (fn.path or "src/" + fn.file)
            changed = (not prior or not old or
                       (fn.text, fn.expansion, fn.file) != (old.text, old.expansion, old.file))
            # A core proof covers the values it receives. The caller can change
            # the arguments or the returned result without changing that proof.
            if row["status"] == WRAPPER:
                was_wrapper = prior and prior["status"] == WRAPPER
                left, was_uncertain = (delegation_calls(original.functions, prior_graph, name, prior["predicate"])
                                       if was_wrapper else (([], []), False))
                right, uncertain = delegation_calls(inv.functions, graph, name, row["predicate"])
                # An unchanged impl ordinal cannot establish that two
                # unresolved external calls still have the same owner.
                if (not was_wrapper or not old or was_uncertain or uncertain or left != right
                        or (old.text, old.expansion) != (fn.text, fn.expansion)):
                    self.add(package_name, name, "delegation", delegation_source(old, left),
                             delegation_source(fn, right), file, fn.start)
                    changed = True
            if not prior:
                if row["kind"] == "no decision" or row["status"] in (OPEN, BLOCKED):
                    self.add(package_name, name, "new classification", "", row["kind"] + " " + row["status"],
                             file, fn.start)
            else:
                for key in ("status", "kind", "decision", "predicate", "client", "control",
                            "reason", "category", "boundary"):
                    if key in prior and prior[key] != row[key]:
                        self.add(package_name, name, key, prior[key], row[key], file, fn.start)
                        changed = True
            if changed and old and row["kind"] == "deciding" and row["status"] in (OPEN, BLOCKED):
                self.add(package_name, name, "unproved decision", old.text, fn.text, file, fn.start)
            if (old.statement if old else "") != fn.statement:
                self.add(package_name, name, "statement", old.statement if old else "", fn.statement,
                         file, fn.line or fn.start)
                changed = True
            if compare_patches(name, prior["control"] if prior else "", row["control"]):
                changed = True
            if changed:
                if row["control"]:
                    controls.add(row["control"])
                select_core(prior)
                select_core(row)
        # Follow references through helper specifications. A changed spec that
        # has no known consumer selects all controls for the owner.
        affected = set(changed_specs)
        while True:
            parents = {name for name, spec in inv.specs.items()
                       if affected.intersection(re.findall(r"\b\w+\b", spec.text))}
            if parents <= affected:
                break
            affected.update(parents)
        used = set()
        for row in rows:
            fn = inv.functions[row["function"]]
            mentions = {row["predicate"], *re.findall(r"\b\w+\b", fn.statement)}
            if affected & mentions:
                if row["control"]:
                    controls.add(row["control"])
                select_core(row)
                used.update(mentions)
        if changed_specs - used:
            controls = None
        by_control = {}
        for row in [*old_rows, *rows]:
            if row["control"]:
                by_control.setdefault(row["control"], set()).add(row["function"])
        new_clients = crate / "formal/client"
        old_assertions = assertions(old_clients) if old_clients and not legacy_formal else {}
        new_assertions = assertions(new_clients)
        for key in sorted(old_assertions.keys() | new_assertions.keys()):
            claim = new_assertions.get(key) or old_assertions[key]
            if claim.scope == "function":
                continue
            by_control.setdefault(key, set()).add(claim.owner)
            if compare_patches(claim.owner, key) and controls is not None:
                controls.add(key)
            if controls is not None and any(row["function"] == claim.owner and row["control"] in controls
                                            for row in rows):
                controls.add(key)
        client_files = {file.relative_to(new_clients) for file in new_clients.rglob("*.rs")}
        if old_clients and not legacy_formal:
            client_files.update(file.relative_to(old_clients) for file in old_clients.rglob("*.rs"))
        for rel in sorted(client_files):
            old, new = read(old_clients / rel) if old_clients else "", read(new_clients / rel)
            if old == new:
                continue
            # Match individual registered assertions by line. For an edit to
            # shared setup or unregistered client code, run all controls.
            left, right = old.splitlines(), new.splitlines()
            a = {entry.line-1: key for key, entry in assertions(old).items()}
            b = {entry.line-1: key for key, entry in assertions(new).items()}
            for op, i, j, k, m in difflib.SequenceMatcher(None, left, right, autojunk=False).get_opcodes():
                if op == "equal":
                    continue
                keys = {a.get(n) for n in range(i, j)} | {b.get(n) for n in range(k, m)}
                names = set().union(*(by_control.get(key, set()) for key in keys))
                if None in keys or not names:
                    controls = None
                elif controls is not None:
                    controls.update(keys)
                if op == "delete":
                    file, line = (old_clients / rel).relative_to(previous_root), i + 1
                else:
                    file, line = (new_clients / rel).relative_to(root), k + 1
                for name in sorted(names or {""}):
                    self.add(package_name, name, "client", "\n".join(left[i:j]), "\n".join(right[k:m]), file, line)
        return controls
