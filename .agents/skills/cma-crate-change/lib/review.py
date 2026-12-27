"""Compare the candidate with a fixed Git tree, including both sides of moves."""
from dataclasses import dataclass, field
import difflib
from pathlib import Path
import re

from audit import OPEN, BLOCKED
from controls import assertions


def read(path):
    return path.read_text() if path.is_file() else ""


REVIEW_CODES = {
    "acceptance": "RULE-ACCEPTANCE", "boundary test removed": "RULE-BOUNDARY", "boundary": "RULE-BOUNDARY",
    "function removed": "RULE-REMOVED", "crate removed": "RULE-REMOVED", "suite coverage": "RULE-SUITE",
    "status": "RULE-CLASSIFICATION", "kind": "RULE-CLASSIFICATION", "new classification": "RULE-CLASSIFICATION",
    "unproved decision": "RULE-UNPROVED", "client": "RULE-CONTROL", "control": "RULE-CONTROL",
}


@dataclass
class Review:
    entries: list = field(default_factory=list)

    def add(self, crate, function, kind, old, new, file, line=1):
        self.entries.append(dict(code=REVIEW_CODES.get(kind, "RULE-CHANGED"), crate=crate, function=function,
                                 kind=kind, old=old, new=new,
                                 file="api/" + str(file), line=line))

    def tests(self, crate, target, old, ran):
        for name in sorted(old - ran):
            self.add(crate, name, "boundary test removed", name, "", f"crates/{crate}/tests/{target}.rs")

    def compare(self, crate, previous, inv, original, rows, old_rows, *, legacy_formal=None):
        """Collect review items independently of the negative-control selection."""
        prefix = Path("crates", crate.name)
        old_clients = legacy_formal or (previous / "formal/client" if previous else None)

        def old_patch(relative):
            if legacy_formal:
                return read(legacy_formal / relative.parent / previous.name / relative.name)
            return read(previous / "formal" / relative)

        before = {r["function"]: r for r in old_rows}
        after = {r["function"]: r for r in rows}
        controls = set()
        if previous:
            for name in sorted(before.keys() - after.keys()):
                old = original.functions.get(name)
                file = (old.path if old else "") or "src/" + before[name]["file"]
                self.add(crate.name, name, "function removed", before[name]["decision"], "",
                         prefix / file, old.start if old else 1)
        changed_specs = set()
        for name in sorted(inv.specs.keys() | original.specs.keys()):
            old, new = original.specs.get(name), inv.specs.get(name)
            left, right = old.text if old else "", new.text if new else ""
            if left != right:
                changed_specs.add(name)
                item = new or old
                self.add(crate.name, name, "spec", left, right, prefix / "src" / item.file, item.start)
        for name, row in after.items():
            fn, old = inv.functions[name], original.functions.get(name)
            prior = before.get(name)
            file = prefix / (fn.path or "src/" + fn.file)
            changed = not old or (fn.text, fn.expansion, fn.file) != (old.text, old.expansion, old.file)
            if not prior:
                if row["kind"] == "no decision" or row["status"] in (OPEN, BLOCKED):
                    self.add(crate.name, name, "new classification", "", row["kind"] + " " + row["status"],
                             file, fn.start)
            else:
                for key in ("status", "kind", "decision", "predicate", "client", "control",
                            "reason", "category", "boundary"):
                    if key in prior and prior[key] != row[key]:
                        self.add(crate.name, name, key, prior[key], row[key], file, fn.start)
                        changed = True
            if changed and old and row["kind"] == "deciding" and row["status"] in (OPEN, BLOCKED):
                self.add(crate.name, name, "unproved decision", old.text, fn.text, file, fn.start)
            if (old.statement if old else "") != fn.statement:
                self.add(crate.name, name, "statement", old.statement if old else "", fn.statement,
                         file, fn.line or fn.start)
                changed = True
            if prior and prior["control"]:
                for sub in ("negative/" + prior["control"] + "-body.patch",
                            "negative/" + prior["control"] + "-definition.patch",
                            "open/" + prior["control"] + ".patch"):
                    rel = Path("formal", sub)
                    left, right = old_patch(Path(sub)), read(crate / rel)
                    if left != right:
                        self.add(crate.name, name, "control", left, right, prefix / rel)
                        changed = True
            if changed and row["control"]:
                controls.add(row["control"])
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
                controls.add(row["control"])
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
            if previous:
                for patch_kind in ("body", "definition"):
                    rel = Path("formal/negative", f"{key}-{patch_kind}.patch")
                    left, right = old_patch(Path("negative", rel.name)), read(crate / rel)
                    if left != right:
                        self.add(crate.name, claim.owner, "control", left, right, prefix / rel)
                        if controls is not None:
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
                for name in sorted(names or {""}):
                    self.add(crate.name, name, "client", "\n".join(left[i:j]), "\n".join(right[k:m]),
                             prefix / "formal/client" / rel, k+1)
        return controls
