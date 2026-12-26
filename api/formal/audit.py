"""Check source coverage against Verus's per-function results."""
import csv
import re

MARKS = {"proved", "proved by core", "stated, proof open", "cannot be stated in this tool"}
FN = re.compile(r'^(\s*)(?:pub(?:\(\w+\))? )?(?:(?:async|const|unsafe|extern(?: "[^"]*")?) )*fn (\w+)\b')
IMPL = re.compile(r"^\s*impl(?:<[^>]+>)? (?:.* for )?(\w+)")
IDS = re.compile(r'(string_id|generated_id)!\(\s*(\w+),')
SKIP = re.compile(r"\b(?:admit|assume\w*|axiom|trusted|external(?:_body|_fn_specification)?|ignore|exec_allows_no_decreases_clause)\b")


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def table(path):
    with open(path, encoding="utf-8") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def product_source(path):
    # Preserve line numbers. Only strip the specific test modules in this crate.
    source = path.read_text()
    return re.sub(r'^#\[cfg\(test\)\]\n(?:mod tests \{.*?^\}|'
                  r'#\[path = "\w+_tests.rs"\]\nmod tests;)',
                  lambda m: "\n" * m[0].count("\n"), source, flags=re.M | re.S)


def functions(src):
    # Include private helpers, hand-written trait methods and each ID macro expansion.
    entries = {}
    for path in sorted(src.rglob("*.rs")):
        rel = path.relative_to(src).as_posix()
        if rel.endswith(("_tests.rs", "_spec.rs")):
            continue
        source = product_source(path)
        prefix = rel[:-3].replace("/", "::")
        lines = source.splitlines()
        owner = ""
        for i, line in enumerate(lines):
            imp = IMPL.match(line)
            if imp:
                owner = imp[1]
            if line == "}":
                owner = ""
            match = FN.match(line)
            if not match:
                require(not re.search(r"\bfn\s+\w+", line.split("//")[0]),
                        f"unrecognized function in {rel} at line {i+1}")
                continue
            method = match[2]
            owners = [owner]
            if rel == "ids.rs":
                macro = next(s.split("! ")[1].split()[0] for s in reversed(lines[:i])
                             if s.startswith("macro_rules!"))
                owners = [name for kind, name in IDS.findall(source) if kind == macro]
            if method == "number":
                owners = ["seconds_from_rfc3339"]
            end = i if line.endswith("}") else next(
                j for j in range(i + 1, len(lines)) if lines[j] == match[1] + "}")
            for typ in owners:
                name = "::".join(s for s in (prefix, typ, method) if s)
                require(name not in entries, "duplicate function " + name)
                previous = i - 2 if "impl_method_marker" in lines[i-1] else i - 1
                entries[name] = (rel, f"{i+1}-{end+1}", lines[previous].strip())
    return entries


def check_body(src):
    for path in src.rglob("*.rs"):
        if path.name.endswith("_tests.rs"):
            continue
        code = re.sub(r"//.*", "", product_source(path))
        bad = SKIP.search(code)
        require(not bad, f"unchecked item in {path} near {bad and bad[0]}")
        if path.name.endswith("_spec.rs"):
            require(not re.search(r"(?<!spec )\bfn\b|#\[cfg|\bimpl (?!vstd::std_specs::(cmp::PartialEqSpecImpl|convert::(Try)?FromSpecImpl))", code),
                    f"executable code in ghost file {path}")
            continue
        # The only ghost-only source imports are a prelude and a spec include.
        code = re.sub(r'#\[cfg\(verus_keep_ghost\)\]\s*(?:use vstd::prelude::\*;|include!\("[\w/]+_spec\.rs"\);)', "", code)
        code = re.sub(r'#\[cfg_attr\(verus_keep_ghost, verus_(?:verify|spec\([^\n]*\))\)\]', "", code)
        code = re.sub(r'#\[cfg_attr\(\s*not\(verus_keep_ghost\),\s*(?:derive\(Serialize, Deserialize\)|derive\(thiserror::Error\)|from|(?:serde|error)\([^\]]*\))\s*\)\]', "", code)
        code = code.replace("#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]", "")
        code = code.replace("#[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]", "")
        require(not re.search(r"verus_keep_ghost|#\s*\[\s*cfg|\bcfg!|#\s*\[\s*verifier", code),
                f"conditional executable body in {path}")


def canonical(path):
    path = re.sub(r"^<([\w:]+) as std::convert::(?:Try)?From<[\w:]+>>::((?:try_)?from)$", r"\1::\2", path)
    path = re.sub(r"^<([\w:]+) as std::default::Default>::default$", r"\1::default", path)
    path = re.sub(r"::<impl [\w:]+::(\w+)>", r"::\1", path)
    return path.replace("::<T>::", "::")


def success_names(result):
    summary = result["verification-results"]
    require(summary["is-verifying-entire-crate"] and summary["success"] and
            summary["errors"] == 0, "whole-crate verification failed")
    modules = result["times-ms"]["smt"]["smt-run-module-times"]
    return {canonical(f["def-path"]) for m in modules for f in m.get("function-breakdown", [])
            if f["success"] and f["mode:"] == "exec"}


def audit(src, logic, rules, result):
    check_body(src)
    expected = functions(src)
    rows = table(logic)
    by_name = {row["function"]: row for row in rows}
    require(len(rows) == len(by_name), "duplicate function in logic inventory")
    require(expected.keys() == by_name.keys(),
            f"function inventory mismatch {expected.keys() ^ by_name.keys()}")
    verified = success_names(result)
    for name, (path, lines, attribute) in expected.items():
        row = by_name[name]
        require(row["status"] in MARKS and row["reason"] and row["decision"], "missing decision " + name)
        if row["status"] == "proved by core":
            core = row["predicate"]
            require(name not in rules and "verus_spec(" not in attribute
                    and core in rules and core in verified and row["client"] == rules[core]["client"],
                    "missing verified decision for wrapper " + name)
        elif row["status"] == "proved":
            require(name in rules and "verus_spec(" in attribute and "ensures" in attribute
                    and rules[name]["predicate"] + "(" in attribute, "missing statement " + name)
            require(name in verified, "missing successful Verus check " + name)
        else:
            require(name not in rules and "verus_spec(" not in attribute,
                    "unreported statement " + name)
        require((path, lines) == (row["file"], row["lines"]), "stale location " + name)
    require(set(rules) <= expected.keys(), "unknown function in coverage")
    for name, row in rules.items():
        require(by_name[name] == row, "wrong proof metadata " + name)
    print(f"{len(rows)} functions accounted for, {len(rules)} with verified statements")
