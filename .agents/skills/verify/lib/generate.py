"""Derive coverage from compiler items, source markers and registered assertions."""
import csv
import difflib
import io
import os
import re
import tempfile

from audit import BLOCKED, CLAIM, OPEN, WRAPPER, require, success_names, table
from catalog import COVERAGE
from refusals import Refusal
from controls import assertions


OBLIGATIONS = ["function", "kind", "status", "decision", "reason", "category", "link"]


def obligations(crate):
    path = crate / "formal/obligations.tsv"
    rows = table(path, OBLIGATIONS) if path.is_file() else []
    declared = {row["function"]: row for row in rows}
    require(len(rows) == len(declared), "INV-MARKER", "duplicate obligation in " + str(path))
    return declared


def marker(fn):
    tags = [line.strip() for line in fn.docs.splitlines() if line.strip().startswith("formal:")]
    return tags, bool(tags or fn.statement)


def source_marker(fn):
    tags, marked = marker(fn)
    require(len(tags) + bool(fn.statement) <= 1, "INV-MARKER", "conflicting source markers")
    if fn.statement:
        return CLAIM
    if not marked:
        return "unmarked"
    tag = re.fullmatch(r"formal: (open|blocked|no decision|core) — (.+)", tags[0])
    require(tag, "INV-MARKER", f"Invalid marker {tags[0]}")
    return {"open": OPEN, "blocked": BLOCKED, "no decision": "no decision", "core": WRAPPER}[tag[1]]


def generate(crate, inventory, partial=False, inherited=frozenset(), allow_unmarked=False, *, package_name):
    registrations = {}
    for key, claim in assertions(crate / "formal/client").items():
        if claim.scope != "function":
            continue
        registrations.setdefault(claim.predicate, []).append((key, claim.client, claim.test))
    declared = obligations(crate)
    if not partial:
        stale = declared.keys() - inventory.functions.keys()
        require(not stale, "INV-UNLISTED", f"function inventory mismatch: extra obligations {sorted(stale)}")
    rows = []
    for name, fn in sorted(inventory.functions.items()):
        tags, marked = marker(fn)
        rules = [line.strip() for line in fn.docs.splitlines()
                 if line.strip().startswith(("Rule —", "Projection —"))]
        saved = declared.get(name)
        require(len(tags) + bool(fn.statement) == 1 or (not marked and (allow_unmarked or name in inherited)),
                "INV-UNMARKED", "missing or contradictory marker " + name)
        require(len(rules) <= 1 and (not rules or fn.statement), "INV-MARKER",
                "multiple obligation declarations for " + name)
        predicate = fn.predicate
        boundary = ""
        if fn.statement:
            kind = "no decision" if rules and rules[0].startswith("Projection") else "deciding"
            rule = rules[0].split(" — ", 1)[1] if rules else fn.statement
            category, status, reason = "proof", CLAIM, "Contract: " + predicate
            if saved and not rules:
                rule, category = (saved[key] for key in ("decision", "category"))
        elif not marked:
            kind, status = "", "unmarked"
            rule, reason, category = "Source marker missing", "Inherited without a source marker", "unmarked"
        else:
            rel = fn.path if fn.path else "src/" + fn.file
            lines = (crate / rel).read_text().splitlines()
            require(fn.start > 1 and lines[fn.start-2].strip() in {"/// " + tags[0], "// " + tags[0]},
                    "INV-MARKER", "marker must be directly above " + name)
            matched = re.fullmatch(r"formal: (open|blocked|no decision|core) — (.+)", tags[0])
            require(matched, "INV-MARKER", "invalid marker " + name)
            label, payload = matched.groups()
            fields = payload.split(" | ")
            kind = "no decision" if label == "no decision" else "deciding"
            if label in ("open", "core"):
                require(len(fields) in (2, 4), "INV-MARKER", f"{label} marker must name its proof link: {name}")
                predicate = fields.pop()
                status = OPEN if label == "open" else WRAPPER
            else:
                status = "no decision" if kind == "no decision" else BLOCKED
                if status == BLOCKED and len(fields) in (2, 4):
                    boundary = fields.pop()
                require(status != BLOCKED or boundary or saved, "BOUNDARY-MISSING", "missing boundary test " + name)
            require(len(fields) in (1, 3) and all(s.strip() for s in fields), "INV-MARKER", "invalid reason " + name)
            rule, category, reason = fields if len(fields) == 3 else (fields[0], label, fields[0])
        if saved and marked:
            require(saved["kind"] == kind and saved["status"] == status,
                    "INV-MARKER", "obligation data conflicts with the source marker for " + name)
            if fn.statement:
                require(not rules or saved["decision"] == rule, "INV-MARKER",
                        "obligation rule conflicts with the source marker for " + name)
            else:
                require(fn.expansion or saved["decision"] == rule, "INV-MARKER",
                        "obligation rule conflicts with the source marker for " + name)
                require(len(fields) != 3 or (saved["reason"], saved["category"]) == (reason, category),
                        "INV-MARKER", "obligation reason conflicts with the source marker for " + name)
            if status in (OPEN, WRAPPER):
                require(predicate == saved["link"], "INV-MARKER", "obligation link conflicts with the source marker for " + name)
            elif status == BLOCKED:
                require(not boundary or boundary == saved["link"], "INV-MARKER",
                        "boundary link conflicts with the source marker for " + name)
                boundary = saved["link"]
            elif status == "no decision":
                boundary = saved["link"]
            rule, category, reason = (saved[key] for key in ("decision", "category", "reason"))
        control, client = "", ""
        if predicate and status != WRAPPER:
            matches = registrations.get(predicate, [])
            if saved and status == CLAIM and saved["link"]:
                matches = [m for m in matches if m[0] == saved["link"]]
            require(len(matches) == 1, "PROOF-CLIENT", "missing or ambiguous client assertion for " + name)
            control, client, boundary = matches[0]
        rows.append(dict(function=name, file=fn.file, decision=rule, status=status, reason=reason,
                         predicate=predicate, client=client, control=control, category=category,
                         crates=package_name, kind=kind, boundary=boundary))
    lookup = {row["function"]: row for row in rows}
    for row in rows:
        if row["status"] == WRAPPER:
            core = lookup.get(row["predicate"])
            if core:
                row["client"] = core["client"]
                row["boundary"] = core["boundary"]
            elif not partial:
                require(False, "PROOF-CLAIM", "missing core for " + row["function"])
    return rows


def confirmed(rows, result, inventory=None):
    passed = success_names(result, inventory)
    for row in rows:
        if row["status"] == CLAIM:
            fn = inventory.functions[row["function"]] if inventory else None
            require(((fn.proof_name or row["function"]) if fn else row["function"]) in passed, "PROOF-MISSING", "missing successful Verus check " + row["function"])
            row["status"] = "proved"


def render(rows):
    out = io.StringIO()
    writer = csv.DictWriter(out, fieldnames=COVERAGE, delimiter="\t", lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
    return out.getvalue()


def compare(crate, rows, static=False, *, package_name, root):
    path = crate / "formal/coverage.tsv"
    actual = path.read_bytes().decode() if path.exists() else ""
    if static:
        # No verifier result is available. Compare declared obligations only.
        if actual:
            previous = table(path, COVERAGE)
            actual = render([dict(row, status=CLAIM) if row["status"] == "proved" else row for row in previous])
    expected = render(rows)
    if actual != expected:
        label = path.relative_to(root).as_posix()
        print("".join(difflib.unified_diff(actual.splitlines(True), expected.splitlines(True),
                                          label, label + " (generated)")), end="")
        raise Refusal("TABLE-STALE", f"Generated table differs for {package_name}", crate=package_name)


def replace(crate, rows):
    path = crate / "formal/coverage.tsv"
    require(all(r["status"] != CLAIM for r in rows), "PROOF-MISSING", "unverified table")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w", encoding="utf-8") as out:
        out.write(render(rows))
    os.chmod(out.name, 0o644)
    os.replace(out.name, path)
    print("Wrote", path)
