"""Check source coverage against Verus's per-function results."""
import csv
import re

from refusals import require

OPEN = "stated, proof open"
BLOCKED = "cannot be stated in this tool"
CLAIM = "statement"
WRAPPER = "proved by core"
MARKS = {"proved", CLAIM, OPEN, BLOCKED, WRAPPER, "no decision"}
SKIP = re.compile(r"\b(?:admit|assume\w*|axiom|trusted|external(?:_body|_fn_specification|_type_specification)?|ignore|exec_allows_no_decreases_clause)\b")


def table(path, fields=None):
    with open(path, encoding="utf-8") as f:
        reader = csv.DictReader(f, delimiter="\t")
        if fields:
            require(reader.fieldnames == fields, "TABLE-FORMAT", f"invalid header in {path}")
        rows = list(reader)
        require(all(None not in row and None not in row.values() for row in rows),
                "TABLE-FORMAT", f"malformed row in {path}")
        return rows


def check_body(src, client):
    # A conservative deny list supplements the compiler inventory. A filename
    # never exempts production code, even if the name ends in _tests.rs.
    clients = [client] if client.is_file() else sorted(client.rglob("*.rs"))
    for path in [*src.rglob("*.rs"), *clients]:
        code = "\n".join(line for line in path.read_text().splitlines() if not line.lstrip().startswith("//"))
        bad = SKIP.search(code)
        require(not bad, "INV-UNCHECKED", f"unchecked item in {path} near {bad and bad[0]}")
        if path.name.endswith("_spec.rs"):
            require(not re.search(r"(?<!spec )\bfn\b|#\[cfg|\bimpl (?!vstd::std_specs::(cmp::PartialEqSpecImpl|convert::(Try)?FromSpecImpl))", code),
                    "INV-CFG", f"executable code in ghost file {path}")
            continue
        code = code.replace("#[cfg(test)]", "")
        # The only ghost-only source imports are a prelude and a spec include.
        code = re.sub(r'#\[cfg\(verus_keep_ghost\)\]\s*(?:use vstd::prelude::\*;|include!\("[\w/]+_spec\.rs"\);)', "", code)
        code = re.sub(r'#\[cfg_attr\(verus_keep_ghost, verus_(?:verify|spec\([^\n]*\))\)\]', "", code)
        code = re.sub(r'#\[cfg_attr\(\s*not\(verus_keep_ghost\),\s*(?:derive\(Serialize, Deserialize\)|derive\(thiserror::Error\)|from|(?:serde|error)\([^\]]*\))\s*\)\]', "", code)
        code = code.replace("#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]", "")
        code = code.replace("#[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]", "")
        code = re.sub(r'#\[cfg_attr\(verus_keep_ghost, verus_spec\(.*\)\)\]', "", code)
        if path in clients:
            code = code.replace("#[verifier::bit_vector]", "")

            allowed_includes = []
            for name in re.findall(r'include!\("([^"]+)"\);', code):
                file = (path.parent / name).resolve()
                if file in [p.resolve() for p in clients] and file != path.resolve():
                    allowed_includes.append(f'include!("{name}");')
            for directive in allowed_includes:
                code = code.replace(directive, "")
        require(not re.search(r"\binclude\s*!|verus_keep_ghost|#\s*\[\s*cfg|\bcfg!|#\s*\[\s*verifier", code),
                "INV-CFG", f"conditional executable body in {path}")


def canonical(path):
    path = re.sub(r"^<([\w:]+) as std::convert::(?:Try)?From<[\w:]+>>::((?:try_)?from)$", r"\1::\2", path)
    path = re.sub(r"^<([\w:]+) as std::default::Default>::default$", r"\1::default", path)
    path = re.sub(r"::<impl [\w:]+::(\w+)>", r"::\1", path)
    return path.replace("::<T>::", "::")


def impl_name(path):
    path = re.sub(r" as (?:std|core)::(?:convert|default)::(?=(?:From|TryFrom|Default)[<>])",
                  " as ", path)
    return re.sub(r"\s+", "", path)


def result_names(result, inventory=None, success=True):
    expected = {impl_name(fn.proof_name or name): fn.proof_name or name
                for name, fn in inventory.functions.items()
                if (fn.proof_name or name).startswith("<")} if inventory else {}
    modules = result["times-ms"]["smt"]["smt-run-module-times"]
    return {expected.get(impl_name(f["def-path"]), canonical(f["def-path"]))
            for m in modules for f in m.get("function-breakdown", [])
            if f["success"] == success and (not success or f["mode:"] == "exec")}


def success_names(result, inventory=None):
    summary = result["verification-results"]
    require(summary["is-verifying-entire-crate"] and summary["success"] and
            summary["errors"] == 0, "PROOF-FAILED", "whole-crate verification failed")
    return result_names(result, inventory)


def drift(expected, rows):
    by_name = {row["function"]: row for row in rows}
    require(len(rows) == len(by_name), "INV-UNLISTED", "duplicate function in logic inventory")
    for name in sorted(expected.keys() | by_name.keys()):
        if name in expected:
            fn = expected[name]
            actual = fn.file
        else:
            actual = "missing function"
        if name not in by_name:
            yield f"{name}: no row, found {actual}"
        else:
            row = by_name[name]
            recorded = row["file"]
            if actual != recorded:
                yield f"{name}: recorded {recorded}, found {actual}"


def counts(rows):
    deciding = [r for r in rows if r["kind"] == "deciding"]
    return {
        "functions": len(rows),
        "deciding": len(deciding),
        "proved": sum(r["status"] == "proved" for r in deciding),
        "open": sum(r["status"] == OPEN for r in deciding),
        "blocked": sum(r["status"] == BLOCKED for r in deciding),
        "no decision": sum(row["kind"] == "no decision" for row in rows),
        "unmarked": sum(row["status"] == "unmarked" for row in rows),
        "verified statements": sum(r["status"] == "proved" for r in rows),
    }


def audit(inventory, rows, result=None):
    expected = inventory.functions
    by_name = {row["function"]: row for row in rows}
    changes = list(drift(expected, rows))
    require(not changes, "INV-UNLISTED", "function inventory mismatch\n" + "\n".join(changes))
    verified = success_names(result, inventory) if result is not None else None
    if verified is not None:
        for name in verified - {fn.proof_name or name for name, fn in expected.items()}:
            derived = re.fullmatch(r"<(.+?) as (?:std|core)::\w+::(\w+)>::(\w+)", name)
            key = ((derived[1].split("<")[0].split("::")[-1], derived[3], derived[2])
                   if derived else (name.split("::")[-2], name.split("::")[-1], "Default")
                   if "::" in name else (name, name, ""))
            require(key in inventory.derived, "INV-UNLISTED", "Verus found an unlisted executable " + name)
    for row in rows:
        name = row["function"]
        fn = expected[name]
        status = row["status"]
        if status == "unmarked":
            require(not fn.statement and not any(row[key] for key in ("predicate", "client", "control", "kind", "boundary")),
                    "INV-MARKER", f"unmarked function carries obligations: {name}")
            continue
        require(status in MARKS and row["reason"].strip() and row["decision"].strip()
                and row["kind"] in {"deciding", "no decision"}, "INV-MARKER", "missing decision " + name)
        if row["kind"] == "deciding" or status in ("proved", CLAIM, OPEN, WRAPPER):
            require(re.fullmatch(r"[\w:-]+", row["boundary"]), "BOUNDARY-MISSING", "missing boundary test " + name)
        if row["kind"] == "no decision":
            require(not fn.choice and status != OPEN, "INV-DECISION", "branch in no decision row " + name)
        else:
            require(status != "no decision", "INV-DECISION", "deciding row without a proof status " + name)
        if status in ("proved", CLAIM):
            require(fn.statement and row["predicate"] == fn.predicate, "PROOF-CLAIM", "missing statement " + name)
            if verified is not None:
                require((fn.proof_name or name) in verified, "PROOF-MISSING", "missing successful Verus check " + name)
        else:
            require(not fn.statement, "PROOF-CLAIM", "unreported statement " + name)
        if status in ("proved", CLAIM, OPEN):
            for key in ("predicate", "client", "control"):
                require(re.fullmatch(r"[A-Za-z_][\w:]*" if key != "control" else r"[A-Za-z_][\w-]*", row[key]), "PROOF-CONTROLS", f"missing {key} {name}")
        elif status == WRAPPER:
            core = by_name.get(row["predicate"])
            require(core and core["status"] in ("proved", CLAIM) and row["client"] == core["client"]
                    and not row["control"], "PROOF-CLAIM", "missing verified core for " + name)
        else:
            require(not any(row[key] for key in ("predicate", "client", "control")),
                    "PROOF-CONTROLS", "unexpected proof metadata " + name)
