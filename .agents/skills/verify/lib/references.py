"""Index resolved uses with rustc's deprecated lint in an isolated check build."""
from collections import defaultdict
from functools import lru_cache
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tomllib

from charter import NON_SERVICE, facts, library, policy
from refusals import Refusal
from rust_surface import NIGHTLY, exports, rustdoc
from tool_pins import HOST
from vocabulary import literal_value, syntax_tree, tokens

MARK = "cma-boundary-use"
LINT = re.compile(r"use of deprecated .*? `([^`]+)`: " + MARK + r" ([a-zA-Z_0-9]+)$")
PLAIN_LINT = re.compile(r"use of deprecated .*? `([^`]+)`(?:: .*)?$")
LIBRARY_KINDS = {"lib", "rlib", "dylib", "proc-macro", "cdylib", "staticlib"}
NONPROD_TARGET_KINDS = {"test", "bench", "example", "custom-build"}
CALLABLE_KINDS = {"function", "macro", "proc_macro"}
SERDE_CARRIER_KINDS = {"struct", "enum", "union", "variant", "struct_field"}
STRUCTURAL_PARENT_KINDS = {"module", "struct", "enum", "union"}
CFG_TRACE_FEATURE = re.compile(r'NameValue\s*\{\s*name:\s*"feature",\s*value:\s*Some\("([^"]+)"\)')
CFG_ATTR_FEATURE = re.compile(r'feature\s*=\s*"([^"]+)"')
IDENT_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def wrapper(tmp, shared, target=None):
    # Cargo fingerprints the workspace wrapper separately. No edits to the sources.
    path = tmp / ("boundary-rustc-target" if target else "boundary-rustc")
    if not shared or not all(re.fullmatch(r"[a-zA-Z_0-9]+", n) for n in shared):
        raise ValueError("F2 expected shared library targets")
    command = 'exec "$@"'
    if target:
        tagger = Path(__file__).resolve().with_name("reference_compiler.py")
        command = f'exec {shlex.quote(sys.executable)} -I -B {shlex.quote(str(tagger))} "$@"'
    path.write_text("""#!/bin/sh
set -eu
case "${3-}" in
    """ + "|".join(sorted(shared)) + """)
        set -- "$@" "-Zcrate-attr=deprecated(note=\\"cma-boundary-use $3\\")" ;;
    *) set -- "$@" --force-warn deprecated ;;
esac
""" + command + "\n")
    path.chmod(0o700)
    return path


def _match_angle(text, start):
    """Return index of '>' matching '<' at start, skipping '->'/'=>' inside generics."""
    if start < 0 or start >= len(text) or text[start] != "<":
        return None
    depth, i = 0, start
    while i < len(text):
        if depth > 0 and text[i:i + 2] in {"->", "=>"}:
            i += 2
            continue
        if text[i] == "<":
            depth += 1
        elif text[i] == ">":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return None


def _unwrap_ufcs(text):
    """Replace balanced '<Self as Trait>' segments with 'Trait'."""
    out, i = [], 0
    while i < len(text):
        if text[i] == "<" and (i == 0 or text[max(0, i - 2):i] == "::"):
            end = _match_angle(text, i)
            if end is not None:
                inner = text[i + 1:end]
                depth = parens = 0
                as_pos, j = None, 0
                while j < len(inner):
                    if depth > 0 and inner[j:j + 2] in {"->", "=>"}:
                        j += 2
                        continue
                    c = inner[j]
                    if c == "<":
                        depth += 1
                    elif c == ">":
                        depth -= 1
                    elif c in "([":
                        parens += 1
                    elif c in ")]":
                        parens -= 1
                    elif depth == 0 and parens == 0 and inner[j:j + 4] == " as ":
                        as_pos = j
                        break
                    j += 1
                if as_pos is not None:
                    out.append(inner[as_pos + 4:].strip())
                    i = end + 1
                    continue
        out.append(text[i])
        i += 1
    return "".join(out)


def normalize_spelling(spelling):
    """Normalize nested generic arguments, '<impl ...>', and UFCS trait paths."""
    while (pos := spelling.find("<impl ")) != -1:
        end = _match_angle(spelling, pos)
        if end is None:
            break
        outer = spelling[:pos]
        inner = spelling[pos + 6:end].strip()
        crate, sep, _ = outer.partition("::")
        if sep and all(IDENT_RE.fullmatch(part) for part in outer.removesuffix("::").split("::")):
            if inner.startswith(crate + "::"):
                outer = ""
        spelling = outer + inner + spelling[end + 1:]
    spelling = _unwrap_ufcs(spelling)
    out, i = [], 0
    while i < len(spelling):
        if spelling[i:i + 3] == "::<" and (end := _match_angle(spelling, i + 2)) is not None:
            i = end + 1
        elif spelling[i] == "<" and (end := _match_angle(spelling, i)) is not None:
            i = end + 1
        else:
            out.append(spelling[i])
            i += 1
    return "".join(out)


def _serde_traits(doc, item):
    if not item:
        return frozenset()
    kind, body = next(iter(item["inner"].items()))
    if kind not in {"struct", "enum", "union"}:
        return frozenset()
    found = set()
    for impl_id in body.get("impls", []):
        impl_item = doc["index"].get(str(impl_id))
        trait_ref = impl_item["inner"]["impl"].get("trait") if impl_item else None
        if not trait_ref:
            continue
        tr_path = doc["paths"].get(str(trait_ref["id"]), {}).get("path") or trait_ref.get("path", "").split("::")
        if tr_path and tr_path[-1] in {"Serialize", "Deserialize"}:
            if len(tr_path) == 1 or any(seg == "serde" or seg.startswith("serde_") for seg in tr_path[:-1]):
                found.add(tr_path[-1])
    return frozenset(found)


def _cfg_features(item):
    if not item:
        return frozenset()
    feats = set()
    for attr in item.get("attrs", []):
        text = attr if isinstance(attr, str) else attr.get("other", "") if isinstance(attr, dict) else ""
        if "CfgTrace(" in text and "Not(" not in text:
            feats.update(CFG_TRACE_FEATURE.findall(text))
        elif "cfg(" in text and "not(" not in text:
            feats.update(CFG_ATTR_FEATURE.findall(text))
    return frozenset(feats)


def _collect_reexports(doc, workspace=None):
    """Map exported relative paths that cross crate boundaries to their defining crate/path."""
    workspace = workspace or {}
    root_name = doc["index"][str(doc["root"])]["name"]
    reexports = {}

    def walk(data, item_id, prefix, stack):
        identity = (data["index"][str(data["root"])]["name"], item_id)
        if identity in stack or (item := data["index"].get(str(item_id))) is None:
            return
        kind, body = next(iter(item["inner"].items()))
        stack = stack | {identity}
        if kind == "use":
            tid = body["id"]
            if body["is_glob"]:
                if str(tid) in data["index"]:
                    target = data["index"][str(tid)]
                    children = (target["inner"].get("module", {}).get("items")
                                or target["inner"].get("enum", {}).get("variants") or [])
                    for child in children:
                        walk(data, child, prefix, stack)
                else:
                    tpath = data["paths"].get(str(tid), {}).get("path", [])
                    if tpath and tpath[0] != root_name and tpath[0] in workspace:
                        dep_doc = workspace[tpath[0]]
                        dep_doc = rustdoc(dep_doc) if isinstance(dep_doc, Path) else dep_doc
                        mod_prefix = "::".join(tpath[1:])
                        prefix_dot = (mod_prefix + "::") if mod_prefix else ""
                        for p, dk, _ in exports(dep_doc, workspace):
                            dep_rel = "::".join(p)
                            if not prefix_dot or dep_rel.startswith(prefix_dot):
                                tail = dep_rel[len(prefix_dot):]
                                reexports["::".join((*prefix, tail))] = {
                                    "target_crate": tpath[0], "target_path": dep_rel,
                                    "target_kind": dk, "orig_name": tail.split("::")[-1],
                                }
            elif str(tid) not in data["index"]:
                info = data["paths"].get(str(tid), {})
                tpath = info.get("path", [])
                if tpath:
                    reexports["::".join((*prefix, body["name"]))] = {
                        "target_crate": tpath[0], "target_path": "::".join(tpath[1:]),
                        "target_kind": info.get("kind") or "external", "orig_name": tpath[-1],
                    }
            else:
                walk(data, tid, prefix, stack)
        elif kind == "module" and item["name"]:
            for child in body["items"]:
                walk(data, child, prefix + (item["name"],), stack)

    for child in doc["index"][str(doc["root"])]["inner"]["module"]["items"]:
        walk(doc, child, (), set())
    return reexports


def crate_catalog(doc, workspace=None):
    """Build export metadata, lookup paths, aliases, re-exports, macros, and variants for one crate."""
    owner = doc["index"][str(doc["root"])]["name"]
    paths, reexport_lookup = defaultdict(set), defaultdict(set)
    variants, macros = defaultdict(set), defaultdict(set)
    export_meta, def_paths, serde_by_path, cfg_by_path = {}, {}, {}, {}
    reexports = _collect_reexports(doc, workspace)
    raw_exports = list(exports(doc, workspace))

    for parts, kind, item in raw_exports:
        key = "::".join(parts)
        parent = "::".join(parts[:-1]) if len(parts) > 1 else None
        parent_kind = export_meta[parent]["kind"] if parent in export_meta else None
        orig_name = item["name"] if item else None
        reexp = reexports.get(key)
        if reexp is None and kind == "external":
            reexp = {"target_crate": "", "target_path": "", "target_kind": "external", "orig_name": parts[-1]}

        paths[key].add(key)
        if orig_name and orig_name != parts[-1]:
            paths["::".join((*parts[:-1], orig_name))].add(key)
        if item is not None:
            tpath = doc["paths"].get(str(item["id"]), {}).get("path", [])
            if len(tpath) >= 2 and tpath[0] == owner:
                def_paths[key] = "::".join(tpath[1:])
                paths[def_paths[key]].add(key)
            elif parent in def_paths and orig_name:
                def_paths[key] = def_paths[parent] + "::" + orig_name
                paths[def_paths[key]].add(key)
        if reexp is not None:
            reexport_lookup[key].add(key)
            if reexp["orig_name"] and reexp["orig_name"] != parts[-1]:
                reexport_lookup["::".join((*parts[:-1], reexp["orig_name"]))].add(key)

        own_serde = _serde_traits(doc, item)
        if own_serde:
            serde_by_path[key] = own_serde
        effective_serde = own_serde or (serde_by_path.get(parent, frozenset()) if kind in {"variant", "struct_field"} else frozenset())
        if effective_serde and kind == "variant":
            serde_by_path[key] = effective_serde

        effective_cfg = _cfg_features(item) | (cfg_by_path.get(parent, frozenset()) if parent else frozenset())
        if effective_cfg:
            cfg_by_path[key] = effective_cfg

        required_trait_item = False
        if parent_kind == "trait" and item is not None:
            if kind == "function":
                required_trait_item = not item["inner"]["function"].get("has_body", False)
            elif kind == "assoc_type":
                required_trait_item = item["inner"]["assoc_type"].get("type") is None
            elif kind == "assoc_const":
                required_trait_item = item["inner"]["assoc_const"].get("value") is None

        if kind == "variant" and item is not None:
            shape = item["inner"]["variant"]["kind"]
            if isinstance(shape, dict) and "struct" in shape:
                for field in shape["struct"]["fields"]:
                    if (fitem := doc["index"].get(str(field))) and fitem.get("name"):
                        variants[f"{owner}::{key}"].add(fitem["name"])

        if kind == "macro" and item is not None and item.get("span"):
            site = item["span"]
            macros[(Path(site["filename"]).as_posix(), site["begin"][0])].add(f"{owner}::{key}")

        export_meta[key] = {
            "kind": kind, "parent": parent, "parent_kind": parent_kind, "orig_name": orig_name,
            "required_trait_item": required_trait_item,
            "serde_traits": effective_serde if kind in SERDE_CARRIER_KINDS else frozenset(),
            "cfg_features": effective_cfg,
            "deprecated": bool(item.get("deprecation")) if item is not None else False,
            "reexport": reexp,
        }

    return {
        "owner": owner, "paths": dict(paths), "reexport_lookup": dict(reexport_lookup),
        "exports": export_meta,
        "variants": dict(variants), "macros": dict(macros),
    }


def public_paths(doc, workspace=None):
    return crate_catalog(doc, workspace)["paths"]


def resolve_detail(paths, spelling):
    """Resolve normalized rustc spelling to ('resolved', path), ('ambiguous', tuple), or ('unresolved', None)."""
    relative = normalize_spelling(spelling).partition("::")[2]
    if not (candidates := sorted(paths.get(relative, ()))):
        return "unresolved", None
    return ("resolved", candidates[0]) if len(candidates) == 1 else ("ambiguous", tuple(candidates))


def resolve(paths, spelling):
    status, value = resolve_detail(paths, spelling)
    return value if status == "resolved" else None


def single_side(users):
    return [f"F2 {name}: only {next(iter(sides))} references it, move it to that side"
            for name, sides in sorted(users.items()) if len(sides) == 1]


def expansion_sites(message):
    # A macro may emit a marked type use without a lint at the invocation.
    for span in message.get("spans", []):
        while span.get("expansion"):
            expansion = span["expansion"]
            if site := expansion.get("def_site_span"):
                yield (Path(site["file_name"]).as_posix(), site["line_start"]), expansion.get("macro_decl_name")
            span = expansion["span"]


def _token_tree_record_fields(tree):
    """Extract explicit field names from struct literals/patterns inside macro TOKEN_TREEs."""
    children = [c for c in tree.get("children", []) if c["kind"] not in {"WHITESPACE", "COMMENT"}]
    for idx, child in enumerate(children):
        if child["kind"] != "TOKEN_TREE":
            continue
        sub = [c for c in child.get("children", []) if c["kind"] not in {"WHITESPACE", "COMMENT"}]
        if sub and sub[0]["kind"] == "L_CURLY" and sub[-1]["kind"] == "R_CURLY":
            path_end = idx - 1
            if path_end >= 0 and children[path_end]["kind"] == "IDENT":
                path_start = path_end
                while (path_start >= 3 and children[path_start - 1]["kind"] == "COLON"
                       and children[path_start - 2]["kind"] == "COLON"
                       and children[path_start - 3]["kind"] == "IDENT"):
                    path_start -= 3
                entries, cur = [], []
                for tok in sub[1:-1]:
                    if tok["kind"] == "COMMA":
                        entries.append(cur)
                        cur = []
                    else:
                        cur.append(tok)
                if cur:
                    entries.append(cur)
                fields = set()
                for item in entries:
                    pos = 0
                    while pos + 1 < len(item) and item[pos]["kind"] == "POUND" and item[pos + 1]["kind"] == "TOKEN_TREE":
                        if _cfg_attribute(item[pos + 1]):
                            break
                        pos += 2
                    while pos < len(item) and item[pos]["kind"] in {"REF_KW", "MUT_KW", "BOX_KW"}:
                        pos += 1
                    if pos >= len(item) or item[pos]["kind"] in {"DOT", "DOT2", "DOLLAR"}:
                        continue
                    if item[pos]["kind"] == "IDENT":
                        rest = item[pos + 1:]
                        if not rest or rest[0]["kind"] in {"COLON", "AT"}:
                            fields.add(item[pos]["text"])
                yield children[path_start]["start"][0], children[path_end]["end"][0], fields
        yield from _token_tree_record_fields(child)


def _cfg_attribute(node):
    attribute = next((t["text"] for t in tokens(node)
                      if t["kind"] not in {"POUND", "L_BRACK", "WHITESPACE", "COMMENT"}), "")
    return attribute in {"cfg", "cfg_attr"}


def record_fields(tree):
    """rustc can mark Enum::Variant but omit explicit fields in a constructor or macro."""
    if tree["kind"] in {"RECORD_EXPR", "RECORD_PAT"}:
        heads = [child for child in tree["children"] if child["kind"] == "PATH"]
        for child in tree["children"]:
            if heads and child["kind"] in {"RECORD_EXPR_FIELD_LIST", "RECORD_PAT_FIELD_LIST"}:
                fields = set()
                for field in child["children"]:
                    if field["kind"] in {"RECORD_EXPR_FIELD", "RECORD_PAT_FIELD"}:
                        parts = field.get("children", [])
                        if any(_cfg_attribute(part) for part in parts if part["kind"] == "ATTR"):
                            continue
                        names = (t["text"] for part in parts if part["kind"] != "ATTR"
                                 for t in tokens(part) if t["kind"] == "IDENT")
                        fields.add(next(names, ""))
                yield heads[0]["start"][0], heads[0]["end"][0], fields
    if tree["kind"] == "TOKEN_TREE":
        yield from _token_tree_record_fields(tree)
        return
    for child in tree.get("children", []):
        yield from record_fields(child)


def _resolve_workspace_file(path, root):
    candidate = path if path.is_absolute() else root / path
    try:
        resolved = candidate.resolve()
        return resolved if resolved.is_file() and resolved.is_relative_to(root.resolve()) else None
    except OSError:
        return None


def variant_uses(sites, variants, uses, root=None):
    root = root or Path.cwd()
    for path, occurrences in sites.items():
        if (resolved := _resolve_workspace_file(path, root)) is None:
            continue
        fields = list(record_fields(syntax_tree(resolved, resolved.read_bytes())))
        for pos, name, side in occurrences:
            for start, end, explicitly_named in fields:
                if start <= pos < end:
                    for field in variants[name] & explicitly_named:
                        uses[name + "::" + field].add(side)


def _written_path_at_span(data, byte_start, byte_end):
    """Return written Rust path segments ending at byte_end covering byte_start."""
    if byte_start is None or byte_end is None or byte_start < 0 or byte_end <= byte_start or byte_end > len(data):
        return []
    leaf = data[byte_start:byte_end].decode("utf-8", errors="ignore").strip()
    parts = [s.strip() for s in normalize_spelling(leaf).split("::") if s.strip()]
    if not parts or not all(IDENT_RE.match(s) for s in parts):
        return []
    pos = byte_start
    ws = {b" ", b"\t", b"\r", b"\n"}
    while pos > 0:
        while pos > 0 and data[pos - 1:pos] in ws:
            pos -= 1
        if pos < 2 or data[pos - 2:pos] != b"::":
            break
        pos -= 2
        while pos > 0 and data[pos - 1:pos] in ws:
            pos -= 1
        if pos > 0 and data[pos - 1:pos] == b">":
            depth = 0
            while pos > 0:
                if depth > 0 and pos >= 2 and data[pos - 2:pos] in {b"->", b"=>"}:
                    pos -= 2
                    continue
                ch = data[pos - 1:pos]
                depth += 1 if ch == b">" else -1 if ch == b"<" else 0
                pos -= 1
                if depth == 0:
                    break
            while pos > 0 and data[pos - 1:pos] in ws:
                pos -= 1
            if pos >= 2 and data[pos - 2:pos] == b"::":
                pos -= 2
            while pos > 0 and data[pos - 1:pos] in ws:
                pos -= 1
        ident_end = pos
        while pos > 0 and (data[pos - 1:pos].isalnum() or data[pos - 1:pos] == b"_"):
            pos -= 1
        if pos == ident_end or not IDENT_RE.match(seg := data[pos:ident_end].decode("utf-8", errors="ignore")):
            break
        parts.insert(0, seg)
    return parts


def _expand_use_tree(text, prefix=()):
    """Expand a Rust use-tree snippet into (local_name, full_path_tuple) pairs."""
    text = text.strip().rstrip(";").strip()
    if not text:
        return []
    items, depth, start = [], 0, 0
    for i, ch in enumerate(text):
        depth += 1 if ch == "{" else -1 if ch == "}" else 0
        if ch == "," and depth == 0:
            items.append(text[start:i].strip())
            start = i + 1
    items.append(text[start:].strip())
    result = []
    for item in items:
        if not item:
            continue
        if "{" in item and item.endswith("}"):
            brace = item.index("{")
            head = item[:brace].strip().rstrip(":").strip()
            head_parts = tuple(p.strip() for p in head.split("::") if p.strip()) if head else ()
            result.extend(_expand_use_tree(item[brace + 1:-1], prefix + head_parts))
        elif " as " in item:
            left, alias = (s.strip() for s in item.rsplit(" as ", 1))
            left_parts = tuple(p.strip() for p in left.split("::") if p.strip())
            full = prefix if left_parts == ("self",) else prefix + left_parts
            if full and alias and alias != "_" and IDENT_RE.match(alias):
                result.append((alias, full))
        else:
            segs = tuple(p.strip() for p in item.split("::") if p.strip())
            if segs and segs[-1] != "*":
                full = prefix if segs == ("self",) else prefix + segs
                if full and IDENT_RE.match(full[-1]):
                    result.append((full[-1], full))
    return result


def _walk_syntax(node):
    yield node
    for child in node.get("children", []):
        yield from _walk_syntax(child)


def _import_paths(use, prefix=()):
    children = use.get("children", [])
    path = next((child for child in children if child["kind"] == "PATH"), None)
    if path is not None:
        prefix += tuple(t["text"] for t in tokens(path) if t["kind"] == "IDENT")
        yield path["start"][0], path["end"][0], prefix
    for child in children:
        if child["kind"] == "USE_TREE_LIST":
            for branch in child.get("children", []):
                if branch["kind"] == "USE_TREE":
                    yield from _import_paths(branch, prefix)


def _reexport_paths(tree, data):
    shadowed, imports = set(), []
    for node in _walk_syntax(tree):
        children = node.get("children", [])
        if node["kind"] == "USE":
            use = next((child for child in children if child["kind"] == "USE_TREE"), None)
            if use is not None:
                text = data[use["start"][0]:use["end"][0]].decode("utf-8", errors="replace")
                shadowed.update(name for name, _ in _expand_use_tree(text))
                shadowed.update(t["text"].removeprefix("r#")
                                for branch in _walk_syntax(use) if branch["kind"] == "RENAME"
                                for t in tokens(branch) if t["kind"] == "IDENT")
                imports.extend(_import_paths(use))
        elif node["kind"] in {"MODULE", "EXTERN_CRATE", "TYPE_ALIAS", "STRUCT", "ENUM", "UNION", "TRAIT"}:
            shadowed.update(t["text"].removeprefix("r#")
                            for child in children if child["kind"] in {"NAME", "NAME_REF", "RENAME"}
                            for t in tokens(child) if t["kind"] == "IDENT")
    return shadowed, imports


def _primary_paths(spans, root, renames, file_cache, source_cache=None):
    for span in spans:
        if not span.get("is_primary") or span.get("expansion"):
            continue
        path = _resolve_workspace_file(Path(span["file_name"]), root)
        if path is None:
            continue
        if path not in file_cache:
            file_cache[path] = path.read_bytes()
        data = file_cache[path]
        start, end = span.get("byte_start"), span.get("byte_end")
        written = _written_path_at_span(data, start, end)
        if source_cache is not None and written:
            if path not in source_cache:
                source_cache[path] = _reexport_paths(syntax_tree(path, data), data)
            shadowed, imports = source_cache[path]
            if len(written) == 1:
                for first, last, parts in imports:
                    if first <= start < end == last and parts and parts[-1] == written[0]:
                        written = parts
                        break
            if written and written[0] in shadowed:
                continue
        if len(written) >= 2:
            yield renames.get(written[0], written[0]), "::".join(written[1:])


def _disambiguate_by_span(owner, candidates, spans, root, renames, file_cache, source_cache):
    # A bare local name may shadow a public alias for the same definition.
    matched = {rel for crate, rel in _primary_paths(spans, root, renames, file_cache, source_cache)
               if crate == owner and rel in candidates}
    return next(iter(matched)) if len(matched) == 1 else None


def _match_reexport_by_span(reexport_targets, spans, root, renames, file_cache, source_cache):
    # A file-wide import table can match inactive imports or bindings from
    # unrelated scopes. Use only paths written at the compiler's own span.
    hits = {f"{crate}::{item}"
            for crate, rel in _primary_paths(spans, root, renames, file_cache, source_cache)
            for owner, item in reexport_targets
            if crate == owner and (rel == item or rel.startswith(item + "::"))}
    return (hits, set()) if len(hits) <= 1 else (set(), hits)


def _is_production_target(record, allowed_targets=None):
    """Return True iff the Cargo JSON record belongs to a production library or src/ binary target."""
    if isinstance(record.get("profile"), dict) and record["profile"].get("test"):
        return False
    target = record.get("target")
    if not target:
        return False
    kinds = set(target.get("kind", []))
    if (kinds & NONPROD_TARGET_KINDS) or not (kinds & (LIBRARY_KINDS | {"bin"})):
        return False
    if "bin" in kinds and target.get("src_path") and record.get("manifest_path"):
        try:
            rel = Path(target["src_path"]).resolve().relative_to(Path(record["manifest_path"]).parent.resolve())
            if not rel.parts or rel.parts[0] != "src":
                return False
        except (ValueError, OSError):
            return False
    if allowed_targets is not None and (pkg_id := record.get("package_id")) in allowed_targets:
        allowed, tname = allowed_targets[pkg_id], target.get("name")
        if not any((k, tname) in allowed or (k in LIBRARY_KINDS and ("lib", None) in allowed) for k in kinds):
            return False
    return True


def _target_key(record):
    target = record["target"]
    return record["package_id"], tuple(target["kind"]), target["name"], target.get("src_path")


def _is_target_artifact(record, target, artifact_root):
    # With an explicit --target, Cargo scopes both final and intermediate
    # target artifacts under the triple. Host units omit that component.
    root = artifact_root / target / "release"
    return any(Path(filename).is_relative_to(root) for filename in record.get("filenames", []))


def _expand_pkg_features(pkg, initial):
    """Return (enabled_features, enabled_opt_deps, dep_feature_forwards) closed over pkg['features']."""
    feat_map = pkg.get("features") or {}
    features, opt_deps, forwards = set(), set(), defaultdict(set)
    stack = list(initial)
    while stack:
        feat = stack.pop()
        if feat in features:
            continue
        if feat in feat_map or feat == "default":
            features.add(feat)
            for item in feat_map.get(feat, []):
                if item.startswith("dep:"):
                    opt_deps.add(item[4:])
                elif "/" in item:
                    dep_part, dep_feat = item.split("/", 1)
                    alias = dep_part.rstrip("?")
                    if not dep_part.endswith("?"):
                        opt_deps.add(alias)
                        # Strong forwarding to an active optional dependency
                        # also enables its same-named feature, if declared.
                        if alias in feat_map and any(
                            dep.get("optional") and (dep.get("rename") or dep["name"]) == alias
                            for dep in _active_dependencies(pkg, {alias}, include_build=True)
                        ):
                            stack.append(alias)
                    forwards[alias].add(dep_feat)
                elif item in feat_map:
                    stack.append(item)
                else:
                    opt_deps.add(item)
        else:
            opt_deps.add(feat)
    return features, opt_deps, forwards


def production_bins(pkg, active_features=None, optional_deps=(), *, dependency_features=None):
    """Select src/ binaries whose required features are active in this build."""
    pkg_dir = Path(pkg["manifest_path"]).parent
    if active_features is None:
        default = ["default"] if "default" in (pkg.get("features") or {}) else []
        enabled, _, _ = _expand_pkg_features(pkg, default)
    else:
        enabled = set(active_features.get(pkg["name"], ()))
        if dependency_features is None:
            dependency_features = active_features
        # Cargo can use an active build edge to satisfy a binary requirement.
        # This does not make the dependency an application caller.
        for dep in _active_dependencies(pkg, optional_deps, include_build=True):
            alias = dep.get("rename") or dep["name"]
            features = set(dep.get("features", ())) | set(dependency_features.get(dep["name"], ()))
            enabled.update(f"{alias}/{feature}" for feature in features)
    bins = []
    for target in pkg.get("targets", []):
        if "bin" not in target.get("kind", []):
            continue
        if src_path := target.get("src_path"):
            try:
                rel = Path(src_path).resolve().relative_to(pkg_dir.resolve())
            except (ValueError, OSError):
                continue
            if not rel.parts or rel.parts[0] != "src":
                continue
        if set(target.get("required-features", [])) <= enabled:
            bins.append(target["name"])
    return sorted(bins)


# F2 checks native release binaries. Keep only target facts fixed by the two
# supported hosts. In particular, CPU features and custom cfgs can vary.
NATIVE_TARGETS = {
    "arm64-macos": ("aarch64-apple-darwin", "macos", "aarch64", "apple", ""),
    "x86-linux": ("x86_64-unknown-linux-gnu", "linux", "x86_64", "unknown", "gnu"),
}


@lru_cache(maxsize=128)
def _target_matches(selector, host):
    if host not in NATIVE_TARGETS:
        raise Refusal("BOUNDARY-REFERENCES", "F2 cannot identify the native Cargo target")
    triple, os_name, arch, vendor, env = NATIVE_TARGETS[host]
    if not selector.startswith("cfg("):
        return selector == triple
    predicates = {"unix": True, "windows": False, "target_family": "unix", "target_abi": "",
                  "target_os": os_name, "target_arch": arch, "target_vendor": vendor,
                  "target_env": env, "target_pointer_width": "64", "target_endian": "little"}
    tree = syntax_tree("Cargo target predicate", f"#[{selector}] mod probe;".encode())
    for meta in _walk_syntax(tree):
        if meta["kind"] == "CFG_META":
            for cfg in meta.get("children", []):
                if cfg["kind"] in {"CFG_ATOM", "CFG_COMPOSITE"}:
                    active = _cfg_value(cfg, (), predicates)
                    if active is not None:
                        return active
    raise Refusal("BOUNDARY-REFERENCES", f"F2 cannot evaluate Cargo target predicate {selector!r}")


def _active_dependencies(pkg, optional_deps, *, include_build=False):
    """Cargo metadata retains inactive target edges even for a package also used by build.rs."""
    kinds = {"normal", "build"} if include_build else {"normal"}
    for dep in pkg.get("dependencies", []):
        if (dep.get("kind") or "normal") not in kinds:
            continue
        if dep.get("optional") and (dep.get("rename") or dep["name"]) not in optional_deps:
            continue
        if not dep.get("target") or _target_matches(dep["target"], HOST):
            yield dep


def _has_proc_macro(pkg):
    return any("proc-macro" in target["kind"] for target in pkg["targets"])


def _executable_packages(packages, side):
    return [pkg for _, pkg in sorted(packages.items())
            if facts(pkg)["side"] == side and facts(pkg)["role"] == "executable"]


def _read_bin_graph(cmd, args, env, output):
    with output.open("w+") as stream:
        subprocess.run(cmd + ["-Z", "unstable-options", "--unit-graph"] + args,
                       env=env, stdout=stream, timeout=900, check=True)
        stream.seek(0)
        graph = json.load(stream)
    if graph.get("version") != 1:
        raise Refusal("BOUNDARY-REFERENCES", "F2 unsupported Cargo unit graph version")
    return graph


def _unit_signatures(graph, roots, primary_packages, identities):
    # Cargo's integer indexes are local to a plan. Intern each unit together
    # with its dependency edges and CARGO_PRIMARY_PACKAGE status. Use the
    # same identities for both plans.
    units = graph["units"]

    @lru_cache(maxsize=None)
    def signature(index):
        if type(index) is not int or not 0 <= index < len(units):
            raise Refusal("BOUNDARY-REFERENCES", "F2 invalid Cargo binary unit index")
        unit = units[index]
        fields = {name: value for name, value in unit.items() if name != "dependencies"}
        edges = []
        for dep in unit["dependencies"]:
            edge = {name: value for name, value in dep.items() if name != "index"}
            edges.append((json.dumps(edge, sort_keys=True), signature(dep["index"])))
        key = (unit["pkg_id"] in primary_packages, json.dumps(fields, sort_keys=True), tuple(sorted(edges)))
        return identities.setdefault(key, len(identities))

    return sorted(signature(index) for index in roots)


def _scoped_bin_commands(roots, source_roots, graph, cmd, env, output):
    identities = {}
    commands = []
    primary_packages = {pkg["id"] for pkg in roots}
    for pkg in roots:
        selected = sorted((key[2], index) for key, index in source_roots.items() if key[0] == pkg["id"])
        if not selected:
            continue
        args = ["-p", pkg["name"], *(arg for name, _ in selected for arg in ("--bin", name))]
        path = output.with_name(f"{output.stem}-{pkg['name']}.json")
        scoped = _read_bin_graph(cmd, args, env, path)
        expected = _unit_signatures(graph, [index for _, index in selected], primary_packages, identities)
        if _unit_signatures(scoped, scoped["roots"], {pkg["id"]}, identities) != expected:
            raise Refusal("BOUNDARY-REFERENCES",
                          f"F2 package-scoped binary plan changed production units for {pkg['name']}")
        commands.append(args)
    return commands


def _cargo_bin_plan(roots, cmd, target, env, output):
    declared, source_bins = set(), {}
    for pkg in roots:
        for binary in pkg.get("targets", []):
            if binary["kind"] != ["bin"]:
                continue
            record = {"package_id": pkg["id"], "manifest_path": pkg["manifest_path"], "target": binary}
            key = _target_key(record)
            declared.add(key)
            if binary.get("src_path") and _is_production_target(record):
                source_bins[key] = binary.get("required-features", [])
    outside_names = {key[2] for key in declared - source_bins.keys()}
    if not any(source_bins.values()) and not any(key[2] in outside_names for key in source_bins):
        return None
    manifest = Path("Cargo.toml")
    if not manifest.is_file():
        return None
    workspace = tomllib.loads(manifest.read_text(encoding="utf-8-sig")).get("workspace", {})
    # Resolver 1 can unify dev features into the host unit used by a bin.
    if workspace.get("resolver") != "2":
        return None

    # Cargo resolves binary requirements through dependencies outside the
    # workspace. Plan all binaries, then compile the selected src/ roots.
    args = ["--bins", *(arg for pkg in roots for arg in ("-p", pkg["name"]))]
    graph = _read_bin_graph(cmd, args, env, output)
    selected, source_roots, seen = {}, {}, set()
    units = graph["units"]
    for index in graph["roots"]:
        if type(index) is not int or not 0 <= index < len(units):
            raise Refusal("BOUNDARY-REFERENCES", "F2 invalid Cargo binary root index")
        unit = units[index]
        key = _target_key({"package_id": unit["pkg_id"], "target": unit["target"]})
        if (key not in declared or key in seen or unit["mode"] != "check"
                or unit["platform"] != target or unit["profile"]["name"] != "release"):
            raise Refusal("BOUNDARY-REFERENCES", "F2 unexpected Cargo binary root")
        seen.add(key)
        if key in source_bins:
            selected[key] = frozenset(unit["features"])
            source_roots[key] = index
    if any(not requirements and key not in selected for key, requirements in source_bins.items()):
        raise Refusal("BOUNDARY-REFERENCES", "F2 incomplete Cargo binary plan")

    # Explicit names match across packages, including disabled and tools
    # binaries. Package-scoped checks may change feature unification, so
    # preflight the full dependency graph of every binary before splitting.
    selected_names = {key[2] for key in selected}
    if not any(key[2] in selected_names for key in declared - selected.keys()):
        return selected, None
    if len(selected) == len(graph["roots"]):
        return selected, [args]
    return selected, _scoped_bin_commands(roots, source_roots, graph, cmd, env, output)


def production_graph(packages, side, *, planned_bins=None):
    """Resolve production executable targets, reachable workspace crates, and active features for one side."""
    roots = _executable_packages(packages, side)
    if not roots:
        raise Refusal("BOUNDARY-REFERENCES", f"F2 no production executable package for {side}")
    # Track host and application features independently, even for one package.
    host_macros = {name for name, pkg in packages.items() if _has_proc_macro(pkg)}
    features = defaultdict(set)
    enabled_opt_deps = defaultdict(set)
    dep_forwards = defaultdict(lambda: defaultdict(set))
    units = set()

    def seed(unit, feats):
        changed = unit not in units
        units.add(unit)
        new_f, new_opt, new_fwd = _expand_pkg_features(packages[unit[0]], feats)
        if not new_f <= features[unit]:
            features[unit].update(new_f)
            changed = True
        if not new_opt <= enabled_opt_deps[unit]:
            enabled_opt_deps[unit].update(new_opt)
            changed = True
        for alias, df in new_fwd.items():
            if not df <= dep_forwards[unit][alias]:
                dep_forwards[unit][alias].update(df)
                changed = True
        return changed

    for pkg in roots:
        defaults = ["default"] if "default" in (pkg.get("features") or {}) else []
        seed((pkg["name"], False), defaults)
        if pkg["name"] in host_macros:
            seed((pkg["name"], True), defaults)

    changed = True
    while changed:
        changed = False
        for pkg_name, host in list(units):
            unit = pkg_name, host
            for dep in _active_dependencies(packages[pkg_name], enabled_opt_deps[unit], include_build=True):
                target_name = dep["name"]
                if not dep.get("path") or target_name not in packages:
                    continue
                alias = dep.get("rename") or target_name
                dep_feats = set(dep.get("features") or []) | dep_forwards[unit].get(alias, set())
                if dep.get("uses_default_features", True) and "default" in (packages[target_name].get("features") or {}):
                    dep_feats.add("default")
                host_dep = host or dep.get("kind") == "build" or target_name in host_macros
                if seed((target_name, host_dep), dep_feats):
                    changed = True

    # Cargo can use features from either dependency unit for alias/feature
    # requirements. Bare feature requirements use only application features.
    reachable = {name for name, host in units if not host}
    active_features = {name: features[name, False] for name in reachable}
    dependency_features = defaultdict(set)
    for (name, _), enabled in features.items():
        dependency_features[name].update(enabled)
    production = {
        name: production_bins(packages[name], active_features, enabled_opt_deps[name, False],
                              dependency_features=dependency_features)
        for name in reachable
    }
    bins = []
    for pkg in roots:
        if planned_bins is not None:
            production[pkg["name"]] = sorted(name for pkg_id, _, name, _ in planned_bins if pkg_id == pkg["id"])
        targets = production[pkg["name"]]
        if not targets:
            raise Refusal("BOUNDARY-REFERENCES", f"F2 {pkg['name']}: no production binary target under src/")
        bins.extend((pkg["name"], target) for target in targets)

    callers, required_built, allowed_targets, dep_renames = {}, set(), {}, {}
    for pkg_name in sorted(reachable):
        pkg = packages[pkg_name]
        if facts(pkg)["side"] != side:
            continue
        pkg_id = pkg["id"]
        callers[pkg_id] = side
        required_built.add(pkg_id)
        allowed = set()
        prod_b = set(production[pkg_name])
        for t in pkg.get("targets", []):
            kinds = set(t.get("kind", []))
            if kinds & LIBRARY_KINDS:
                allowed.add(("lib", None))
                allowed.update((k, t["name"]) for k in kinds & LIBRARY_KINDS)
            if "bin" in kinds and t["name"] in prod_b:
                allowed.add(("bin", t["name"]))
        allowed_targets[pkg_id] = allowed
        dep_renames[pkg_id] = {
            dep["rename"].replace("-", "_"): lib_t
            for dep in _active_dependencies(pkg, enabled_opt_deps[pkg_name, False])
            if dep.get("path") and dep.get("rename") and dep["name"] in packages
            and (lib_t := next((t["name"] for t in packages[dep["name"]].get("targets", [])
                                if LIBRARY_KINDS & set(t.get("kind", []))), None))
        }
    return {
        "bins": bins, "callers": callers, "required_built": required_built,
        "required_bins": {(packages[name]["id"], target) for name, target in bins},
        "expected_features": {packages[name]["id"]: features for name, features in active_features.items()},
        "allowed_targets": allowed_targets, "active_features": active_features,
        "dep_renames": dep_renames,
    }


def _cfg_value(node, active_features, target_cfg=None):
    atoms = [token for token in tokens(node) if token["kind"] not in {"WHITESPACE", "COMMENT"}]
    if not atoms:
        return None
    name = atoms[0]["text"]
    if node["kind"] == "CFG_ATOM":
        if target_cfg is not None:
            if len(atoms) == 1 and name in {"unix", "windows"}:
                return target_cfg[name]
            if (name.startswith("target_") and name in target_cfg and len(atoms) == 3
                    and atoms[1]["text"] == "=" and atoms[2]["kind"] == "STRING"):
                return target_cfg[name] == literal_value(atoms[2]["text"])
            return None
        if name == "test":
            return False
        if name == "feature" and len(atoms) == 3 and atoms[1]["text"] == "=":
            return atoms[2]["text"].strip('"') in active_features
        return None
    values = [_cfg_value(child, active_features, target_cfg) for child in node.get("children", [])
              if child["kind"] in {"CFG_ATOM", "CFG_COMPOSITE"}]
    if name == "not" and len(values) == 1:
        return None if values[0] is None else not values[0]
    if name == "all":
        return False if False in values else None if None in values else True
    if name == "any":
        return True if True in values else None if None in values else False
    return None


def _node_is_nonprod_cfg(node, active_features):
    for attr in node.get("children", []):
        if attr["kind"] != "ATTR":
            continue
        for meta in attr.get("children", []):
            if meta["kind"] == "CFG_META":
                for cfg in meta.get("children", []):
                    if cfg["kind"] in {"CFG_ATOM", "CFG_COMPOSITE"} and _cfg_value(cfg, active_features) is False:
                        return True
    return False


def _nonprod_mod_files(pkg_dir, active_features):
    src_dir = pkg_dir / "src"
    if not src_dir.is_dir():
        return set()
    files, dirs = set(), set()
    for rs_file in sorted(src_dir.rglob("*.rs")):
        data = rs_file.read_bytes()
        if b"cfg" not in data or b"mod " not in data:
            continue
        try:
            tree = syntax_tree(rs_file, data)
        except (OSError, ValueError, subprocess.SubprocessError):
            continue

        def walk(node):
            if (node["kind"] == "MODULE" and _node_is_nonprod_cfg(node, active_features)
                    and not any(c["kind"] == "ITEM_LIST" for c in node.get("children", []))):
                if name_node := next((c for c in node.get("children", []) if c["kind"] == "NAME"), None):
                    mod_name = "".join(t["text"] for t in tokens(name_node) if t["kind"] == "IDENT")
                    if mod_name:
                        base = rs_file.parent if rs_file.stem in {"lib", "main", "mod"} else rs_file.parent / rs_file.stem
                        for cand in (base / f"{mod_name}.rs", base / mod_name / "mod.rs"):
                            if cand.is_file():
                                files.add(cand.resolve())
                        if (base / mod_name).is_dir():
                            dirs.add((base / mod_name).resolve())
            for c in node.get("children", []):
                walk(c)

        walk(tree)
    if dirs:
        files.update(f.resolve() for f in src_dir.rglob("*.rs") if any(f.resolve().is_relative_to(d) for d in dirs))
    return files


def _qualified_paths(text):
    """Read path segments and skip balanced turbofish arguments."""
    head = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*::\s*")
    segment = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\b")
    separator = re.compile(r"\s*::\s*")
    cursor = 0
    while match := head.search(text, cursor):
        parts = [match[1]]
        cursor = match.end()
        while True:
            if text.startswith("<", cursor):
                end = _match_angle(text, cursor)
                following = separator.match(text, end + 1) if end is not None else None
                if following is None:
                    break
                cursor = following.end()
            part = segment.match(text, cursor)
            if part is None:
                break
            parts.append(part[0])
            cursor = part.end()
            following = separator.match(text, cursor)
            if following is None:
                break
            cursor = following.end()
        if len(parts) > 1:
            yield parts


def _extract_nonprod_refs_from_text(text, crate_aliases, catalog_exports, outer_uses=""):
    """Match qualified or use-imported references to crate_aliases inside a non-production Rust snippet."""
    found, bindings = set(), defaultdict(set)
    clean = re.sub(r"//[^\n]*", "", text)
    if outer_uses:
        for match in re.finditer(r"\buse\s+([^;]+);", re.sub(r"//[^\n]*", "", outer_uses)):
            for local, full in _expand_use_tree(match.group(1)):
                if full[0] in crate_aliases:
                    bindings[local].add((crate_aliases[full[0]], "::".join(full[1:])))
    for match in re.finditer(r"\buse\s+([^;]+);", clean):
        for local, full in _expand_use_tree(match.group(1)):
            if full[0] in crate_aliases:
                owner, rel = crate_aliases[full[0]], "::".join(full[1:])
                if rel in catalog_exports[owner]:
                    found.add(f"{owner}::{rel}")
                bindings[local].add((owner, rel))
    for parts in _qualified_paths(clean):
        if parts[0] in crate_aliases:
            owner = crate_aliases[parts[0]]
            for end in range(len(parts), 1, -1):
                if (rel := "::".join(parts[1:end])) in catalog_exports[owner]:
                    found.add(f"{owner}::{rel}")
        elif parts[0] in bindings and len(bindings[parts[0]]) == 1:
            owner, base_rel = next(iter(bindings[parts[0]]))
            cparts = ((base_rel + "::" if base_rel else "") + "::".join(parts[1:])).split("::")
            for end in range(len(cparts), 0, -1):
                if (rel := "::".join(cparts[:end])) in catalog_exports[owner]:
                    found.add(f"{owner}::{rel}")
    for match in re.finditer(r"\bimpl\b[^{]*\b([A-Za-z_][A-Za-z0-9_:]*)\s+for\b", clean):
        tparts = normalize_spelling(match.group(1)).split("::")
        owner_rel = ((crate_aliases[tparts[0]], "::".join(tparts[1:])) if tparts[0] in crate_aliases
                     else next(iter(bindings[tparts[0]])) if (len(tparts) == 1 and len(bindings.get(tparts[0], ())) == 1)
                     else None)
        if owner_rel:
            owner, rel = owner_rel
            if rel in catalog_exports[owner] and catalog_exports[owner][rel]["kind"] == "trait":
                found.add(f"{owner}::{rel}")
                for exp_rel, meta in catalog_exports[owner].items():
                    if exp_rel.startswith(rel + "::") and meta.get("required_trait_item"):
                        found.add(f"{owner}::{exp_rel}")
    return found


def nonproduction_references(packages, catalogs, prod_active_features, prod_callers, targets=None):
    """Find references to unobserved shared items inside client test/fixture/non-default scopes (never promoted)."""
    nonprod = defaultdict(set)
    catalog_exports = {owner: cat["exports"] for owner, cat in catalogs.items()}
    shared_pkg_to_lib = {
        pkg["name"]: lib for pkg in packages.values()
        if facts(pkg)["side"] == "shared"
        and (lib := next((t["name"] for t in pkg.get("targets", []) if LIBRARY_KINDS & set(t.get("kind", []))), None)) in catalogs
    }
    for pkg in packages.values():
        side = facts(pkg)["side"]
        if side in NON_SERVICE:
            continue
        crate_aliases = {}
        for dep in pkg.get("dependencies", []):
            if dep.get("path") and dep["name"] in shared_pkg_to_lib:
                owner = shared_pkg_to_lib[dep["name"]]
                crate_aliases[(dep.get("rename") or dep["name"]).replace("-", "_")] = owner
                crate_aliases[owner] = owner
        if not crate_aliases:
            continue
        pkg_dir = Path(pkg["manifest_path"]).parent
        in_prod = pkg["id"] in prod_callers
        active_feats = prod_active_features.get(pkg["name"], set())
        bins = ({name for kind, name in targets.get(pkg["id"], ()) if kind == "bin"}
                if targets is not None else set(production_bins(pkg)))
        prod_bin_files = {Path(t["src_path"]).resolve() for t in pkg.get("targets", [])
                          if "bin" in t.get("kind", []) and t["name"] in bins and t.get("src_path")}
        nonprod_target_files = {Path(t["src_path"]).resolve() for t in pkg.get("targets", [])
                                if t.get("src_path") and (set(t.get("kind", [])) & NONPROD_TARGET_KINDS
                                                          or ("bin" in t.get("kind", []) and Path(t["src_path"]).resolve() not in prod_bin_files))}
        nonprod_mod_files = _nonprod_mod_files(pkg_dir, active_feats) if in_prod else set()
        alias_bytes = [alias.encode("utf-8") for alias in crate_aliases]
        for rs_file in sorted(pkg_dir.rglob("*.rs")):
            rel_parts = rs_file.relative_to(pkg_dir).parts
            if "target" in rel_parts:
                continue
            data = rs_file.read_bytes()
            if not any(b in data for b in alias_bytes):
                continue
            resolved = rs_file.resolve()
            if not in_prod or resolved in nonprod_target_files or resolved in nonprod_mod_files or (rel_parts and rel_parts[0] != "src"):
                for ref in _extract_nonprod_refs_from_text(data.decode("utf-8", errors="ignore"), crate_aliases, catalog_exports):
                    nonprod[ref].add(side)
                continue
            if b"cfg" not in data:
                continue
            try:
                tree = syntax_tree(resolved, data)
            except (OSError, ValueError, subprocess.SubprocessError):
                continue
            top_uses = "\n".join(re.findall(r"(?m)^\s*(?:pub\s+)?use\s+[^;]+;", data.decode("utf-8", errors="ignore")))

            def collect(node):
                if _node_is_nonprod_cfg(node, active_feats):
                    snippet = data[node["start"][0]:node["end"][0]].decode("utf-8", errors="ignore")
                    for ref in _extract_nonprod_refs_from_text(snippet, crate_aliases, catalog_exports, outer_uses=top_uses):
                        nonprod[ref].add(side)
                    return
                for c in node.get("children", []):
                    collect(c)

            collect(tree)
    return nonprod


def classify_unobserved(catalogs, uses, nonprod_uses=None, prod_features=None, trait_impls=None, *, services):
    """Classify every unobserved exported path with its precise reason and blocking flag."""
    nonprod_uses = nonprod_uses or {}
    prod_features = prod_features or {}
    trait_impls = trait_impls or {}
    reports = []
    for owner in sorted(catalogs):
        export_meta = catalogs[owner]["exports"]
        owner_prod_feats = prod_features.get(owner)
        for rel in sorted(export_meta):
            full = f"{owner}::{rel}"
            if uses.get(full):
                continue
            meta = export_meta[rel]
            kind = meta["kind"]
            desc_sides = {s for other_rel in export_meta if other_rel.startswith(rel + "::")
                          for s in uses.get(f"{owner}::{other_rel}", ())}

            if kind in STRUCTURAL_PARENT_KINDS and (kind == "module" or desc_sides):
                if len(desc_sides) >= 2:
                    reports.append((full, "structural-parent", False,
                                    f"F2 unobserved {full} [structural-parent]: {kind} path not directly warned by rustc; "
                                    f"members observed on {', '.join(sorted(desc_sides))}"))
                elif len(desc_sides) == 1:
                    only = next(iter(desc_sides))
                    reports.append((full, "structural-parent", True,
                                    f"F2 unobserved {full} [structural-parent]: {kind} has members observed only on {only}, "
                                    f"move it to that side"))
                else:
                    reports.append((full, "structural-parent", True,
                                    f"F2 unobserved {full} [structural-parent]: {kind} has no observed production members"))
            elif kind == "trait":
                if len(desc_sides) >= 2:
                    reports.append((full, "trait-definition", False,
                                    f"F2 unobserved {full} [trait-definition]: trait not directly warned by rustc; "
                                    f"trait items observed on {', '.join(sorted(desc_sides))}"))
                elif len(desc_sides) == 1:
                    only = next(iter(desc_sides))
                    reports.append((full, "trait-definition", True,
                                    f"F2 unobserved {full} [trait-definition]: trait items observed only on {only}, "
                                    f"move it to that side"))
                elif nonprod_uses.get(full):
                    reports.append((full, "test-only", True,
                                    f"F2 unobserved {full} [test-only]: trait observed only in non-production scopes "
                                    f"({', '.join(sorted(nonprod_uses[full]))}); no production callers"))
                else:
                    reports.append((full, "trait-definition", True,
                                    f"F2 unobserved {full} [trait-definition]: trait has no observed production callers or "
                                    f"implementations, remove or make private"))
            elif meta.get("parent_kind") == "trait" and meta.get("required_trait_item"):
                impl_sides = trait_impls.get(full, set())
                if len(impl_sides) >= 2 and impl_sides == services:
                    reports.append((full, "trait-definition", False,
                                    f"F2 unobserved {full} [trait-definition]: no direct call diagnostic; "
                                    f"required member implemented on {', '.join(sorted(impl_sides))}"))
                elif impl_sides:
                    only = next(iter(impl_sides))
                    reports.append((full, "trait-definition", True,
                                    f"F2 unobserved {full} [trait-definition]: required member implementation "
                                    f"observed only on {only}; review its placement"))
                elif sides := nonprod_uses.get(full):
                    reports.append((full, "test-only", True,
                                    f"F2 unobserved {full} [test-only]: trait item observed only in non-production scopes "
                                    f"({', '.join(sorted(sides))}); no production callers"))
                else:
                    reports.append((full, "trait-definition", True,
                                    f"F2 unobserved {full} [trait-definition]: required trait item has no observed "
                                    f"production calls or explicit implementations"))
            elif (reexp := meta.get("reexport")) is not None:
                tc, tp = reexp.get("target_crate", ""), reexp.get("target_path", "")
                label = f"{tc}::{tp}" if tc and tp else tc or "external"
                if tc and tc not in catalogs:
                    reports.append((full, "external-reexport", True,
                                    f"F2 review {full} [external-reexport]: re-exports {label} outside shared "
                                    f"deprecation probe (no proven production caller)"))
                elif nonprod_uses.get(full):
                    reports.append((full, "test-only", True,
                                    f"F2 unobserved {full} [test-only]: re-export of {label} observed only in "
                                    f"non-production scopes ({', '.join(sorted(nonprod_uses[full]))}); no production callers"))
                else:
                    reports.append((full, "reexport", True,
                                    f"F2 unobserved {full} [reexport]: re-export of {label} has no observed "
                                    f"production callers, remove unused re-export"))
            elif owner_prod_feats is not None and (inactive := sorted(meta["cfg_features"] - owner_prod_feats)):
                reports.append((full, "test-only", True,
                                f"F2 unobserved {full} [test-only]: gated by non-production feature(s) "
                                f"{', '.join(inactive)} with no production callers"))
            elif nonprod_uses.get(full):
                reports.append((full, "test-only", True,
                                f"F2 unobserved {full} [test-only]: observed only in non-production targets/scopes "
                                f"({', '.join(sorted(nonprod_uses[full]))}); no production callers"))
            elif meta.get("serde_traits"):
                trait_list = "/".join(sorted(meta["serde_traits"]))
                reports.append((full, "serialization", True,
                                f"F2 unobserved {full} [serialization]: {kind} on {trait_list} type has no proven "
                                f"production caller (serialization alone is not caller evidence)"))
            elif kind in CALLABLE_KINDS:
                if kind in {"macro", "proc_macro"}:
                    reports.append((full, "callable", True,
                                    f"F2 unobserved {full} [callable]: macro has no observed production diagnostic "
                                    f"(remove if unused, or review if expansion emits no marked item)"))
                else:
                    reports.append((full, "callable", True,
                                    f"F2 unobserved {full} [callable]: {kind} has no observed production callers, "
                                    f"remove or make private"))
            else:
                reports.append((full, "unobserved", True,
                                f"F2 unobserved {full} [unobserved]: {kind} has no observed production callers, "
                                f"remove or make private"))
    return reports


def _trait_impl_members(tree):
    """Yield source positions for trait heads and their explicit unconditional members."""
    if tree["kind"] == "IMPL":
        parts = tree.get("children", [])
        impl_for = next((i for i, node in enumerate(parts) if node["kind"] == "FOR_KW"), None)
        if impl_for is not None:
            trait_type = next((node for node in parts[:impl_for] if node["kind"] == "PATH_TYPE"), None)
            items = next((node for node in parts[impl_for + 1:] if node["kind"] == "ASSOC_ITEM_LIST"), None)
            if trait_type is not None and items is not None:
                members = set()
                for item in items.get("children", []):
                    if item["kind"] not in {"FN", "CONST", "TYPE_ALIAS"}:
                        continue
                    children = item.get("children", [])
                    if any(_cfg_attribute(child) for child in children if child["kind"] == "ATTR"):
                        continue
                    name = next((next(tokens(child))["text"] for child in children
                                 if child["kind"] == "NAME" and child.get("children")), None)
                    if name:
                        members.add(name)
                yield trait_type["start"][0], trait_type["end"][0], members
    for child in tree.get("children", []):
        yield from _trait_impl_members(child)


def _observed_impl_members(spans, root, cache):
    for span in spans:
        if not span.get("is_primary") or span.get("expansion"):
            continue
        path = _resolve_workspace_file(Path(span["file_name"]), root)
        if path is None:
            continue
        if path not in cache:
            cache[path] = list(_trait_impl_members(syntax_tree(path, path.read_bytes())))
        for start, end, members in cache[path]:
            first, last = span["byte_start"], span["byte_end"]
            if start <= first < last <= end:
                yield from members


def _normalize_catalogs(shared, macros=None, variants=None):
    catalogs = {}
    for owner, data in shared.items():
        if isinstance(data, dict) and "exports" in data and "paths" in data:
            catalogs[owner] = data
        else:
            export_meta = {
                key: {"kind": "item", "parent": key.rsplit("::", 1)[0] if "::" in key else None,
                      "parent_kind": None, "orig_name": key.split("::")[-1], "required_trait_item": False,
                      "serde_traits": frozenset(), "cfg_features": frozenset(), "deprecated": False, "reexport": None}
                for vals in data.values() for key in vals
            }
            catalogs[owner] = {
                "owner": owner, "paths": data, "reexport_lookup": {},
                "exports": export_meta,
                "variants": {k: v for k, v in (variants or {}).items() if k.startswith(owner + "::")},
                "macros": {k: {p for p in v if p.startswith(owner + "::")}
                           for k, v in (macros or {}).items() if any(p.startswith(owner + "::") for p in v)},
            }
    return catalogs


def _collect_stream(rows, callers, catalogs, state, allowed_targets=None, dep_renames=None,
                    root=None, required_built=None, required_bins=(), expected_features=None,
                    native_target=None, artifact_root=None, planned_bins=None, expected_builds=1):
    """Parse one Cargo JSON stream into state, enforcing target/profile boundaries and build completeness."""
    root = root or Path.cwd()
    dep_renames = dep_renames or {}
    built, built_bins, finished = set(), set(), []
    expected_features = expected_features or {}

    all_macros, all_variants, deprecated_items = defaultdict(set), {}, {}
    target_to_reexports = defaultdict(list)
    for owner, cat in catalogs.items():
        for site, paths in cat.get("macros", {}).items():
            all_macros[(Path(site[0]).as_posix(), site[1])].update(paths)
        all_variants.update(cat.get("variants", {}))
        deprecated_items[owner] = {rel for rel, meta in cat["exports"].items() if meta.get("deprecated")}
        for rel, meta in cat["exports"].items():
            reexp = meta.get("reexport")
            if reexp and reexp.get("target_crate") in catalogs and reexp.get("target_path"):
                tc = reexp["target_crate"]
                st, resolved_target = resolve_detail(catalogs[tc]["paths"], f"{tc}::{reexp['target_path']}")
                trel = resolved_target if st == "resolved" else reexp["target_path"]
                target_to_reexports[(tc, trel)].append((owner, rel))

    # Cargo's compiler-message precedes the artifact and carries no profile.
    # A binary in the same package cannot establish the library's profile.
    messages, configurations = [], defaultdict(set)
    for line in rows:
        record = json.loads(line)
        reason = record["reason"]
        if reason == "build-finished":
            finished.append(record["success"] is True)
            continue
        pkg_id = record.get("package_id")
        if reason == "compiler-message" and pkg_id in callers:
            messages.append(record)
        if reason != "compiler-artifact":
            continue
        if native_target and not _is_target_artifact(record, native_target, artifact_root):
            continue
        is_prod = _is_production_target(record, allowed_targets)
        features = frozenset(record.get("features", ()))
        if pkg_id in callers:
            profile = frozenset(record.get("profile", {}).items())
            configurations[_target_key(record)].add((is_prod, features, profile))
        if not is_prod:
            continue
        target = record["target"]
        tname = target["name"]
        if pkg_id in expected_features and (unexpected := features - expected_features[pkg_id]):
            names = ", ".join(sorted(unexpected))
            raise Refusal("BOUNDARY-REFERENCES",
                          f"F2 {tname} compiled with unexpected production features: {names}")
        if "bin" in target["kind"]:
            if planned_bins is not None and planned_bins.get(_target_key(record)) != features:
                raise Refusal("BOUNDARY-REFERENCES", f"F2 binary artifact disagrees with Cargo plan: {tname}")
            built_bins.add((pkg_id, tname))
        if (tname in catalogs and (set(target["kind"]) & LIBRARY_KINDS)
                and (not expected_features or pkg_id in expected_features)):
            state["prod_features"][tname].update(features)
        if pkg_id in callers:
            built.add(pkg_id)

    file_cache, impl_cache, source_cache = {}, {}, {}
    for record in messages:
        pkg_id = record["package_id"]
        caller = callers[pkg_id]
        msg = record["message"]
        is_prod = _is_production_target(record, allowed_targets)
        if is_prod and native_target:
            if "cma_boundary_target" not in msg:
                raise Refusal("BOUNDARY-REFERENCES", "F2 compiler diagnostic lacks a target unit")
            is_prod = msg["cma_boundary_target"] == native_target
        if is_prod:
            matching = configurations[_target_key(record)]
            is_prod = any(prod for prod, _, _ in matching)
            if is_prod and len(matching) > 1:
                raise Refusal("BOUNDARY-REFERENCES",
                              f"F2 ambiguous artifact configurations for {record['target']['name']}")
        if msg["level"] == "error":
            print(msg["rendered"])
        sink_uses = state["uses"] if is_prod else state["nonprod_uses"]

        for site, macro_decl in expansion_sites(msg):
            macro_paths = sorted(all_macros.get(site, ()))
            if len(macro_paths) == 1:
                sink_uses[macro_paths[0]].add(caller)
            elif len(macro_paths) > 1:
                decl = macro_decl.rstrip("!").strip() if macro_decl else ""
                hits = [p for p in macro_paths if decl and (p == decl or p.endswith("::" + decl))]
                if len(hits) == 1:
                    sink_uses[hits[0]].add(caller)
                elif is_prod:
                    state["ambiguous"].add(
                        f"F2 review ambiguous macro expansion at {site[0]}:{site[1]}: matches {', '.join(macro_paths)}"
                    )

        if (msg.get("code") or {}).get("code") != "deprecated":
            continue
        spelling = owner = None
        if MARK in msg["message"]:
            match = LINT.fullmatch(msg["message"])
            if not match:
                raise ValueError("F2 unsupported rustc diagnostic: " + msg["message"])
            spelling, owner = match.groups()
        else:
            plain = PLAIN_LINT.fullmatch(msg["message"])
            if not plain or "::" not in plain.group(1):
                continue
            cand_spelling = plain.group(1)
            lead = normalize_spelling(cand_spelling).split("::")[0]
            if lead not in catalogs:
                continue
            relative = normalize_spelling(cand_spelling).partition("::")[2]
            if deprecated_items[lead].intersection(catalogs[lead]["paths"].get(relative, ())):
                spelling, owner = cand_spelling, lead
            else:
                continue

        if "::" not in spelling:
            continue
        if owner not in catalogs:
            if is_prod:
                state["unknown"].add(f"F2 inspect unresolved reference {owner} via {spelling}")
            continue

        norm_parts = normalize_spelling(spelling).split("::")
        lead = norm_parts[0]
        renames = dep_renames.get(pkg_id, {})

        # Case A: rustc spelling itself names a re-exporting shared crate.
        resolved_via_reexport = False
        if lead != owner and lead in catalogs and catalogs[lead].get("reexport_lookup"):
            rlookup = catalogs[lead]["reexport_lookup"]
            rstatus, rval = resolve_detail(rlookup, spelling)
            if rstatus == "unresolved" and len(norm_parts) >= 3:
                for end in range(len(norm_parts) - 1, 1, -1):
                    rstatus, rval = resolve_detail(rlookup, "::".join(norm_parts[:end]))
                    if rstatus != "unresolved":
                        break
            if rstatus == "ambiguous":
                if picked := _disambiguate_by_span(
                    lead, rval, msg.get("spans", []), root, renames, file_cache, source_cache
                ):
                    rstatus, rval = "resolved", picked
                elif is_prod:
                    state["ambiguous"].add(f"F2 review ambiguous re-export {lead} via {spelling}: matches {', '.join(rval)}")
            if rstatus == "resolved":
                reexp = catalogs[lead]["exports"].get(rval, {}).get("reexport")
                if reexp and reexp.get("target_crate") == owner and reexp.get("target_path"):
                    tstatus, tval = resolve_detail(catalogs[owner]["paths"], f"{owner}::{reexp['target_path']}")
                    if tstatus == "resolved" and len(norm_parts) == len(rval.split("::")) + 1:
                        status, value, resolved_via_reexport = "resolved", tval, True
                        if normalize_spelling(spelling) == f"{lead}::{rval}":
                            sink_uses[f"{lead}::{rval}"].add(caller)

        if not resolved_via_reexport:
            status, value = resolve_detail(catalogs[owner]["paths"], spelling)
            if status == "ambiguous":
                if picked := _disambiguate_by_span(
                    owner, value, msg.get("spans", []), root, renames, file_cache, source_cache
                ):
                    status, value = "resolved", picked
                else:
                    if is_prod:
                        state["ambiguous"].add(f"F2 review ambiguous reference {owner} via {spelling}: matches {', '.join(value)}")
                    continue
        if status != "resolved":
            if is_prod:
                state["unknown"].add(f"F2 inspect unresolved reference {owner} via {spelling}")
            continue

        name = f"{owner}::{value}"
        sink_uses[name].add(caller)
        if is_prod and catalogs[owner]["exports"][value]["kind"] == "trait":
            for member in _observed_impl_members(msg.get("spans", []), root, impl_cache):
                rel = value + "::" + member
                if catalogs[owner]["exports"].get(rel, {}).get("required_trait_item"):
                    state["trait_impls"][f"{owner}::{rel}"].add(caller)

        reexp_candidates = list(target_to_reexports.get((owner, value), ()))
        if "::" in value:
            parent_val = value.rsplit("::", 1)[0]
            reexp_candidates.extend(target_to_reexports.get((owner, parent_val), ()))
        if reexp_candidates:
            proven, ambiguous = _match_reexport_by_span(
                reexp_candidates, msg.get("spans", []), root, renames, file_cache, source_cache
            )
            for reexport in proven:
                sink_uses[reexport].add(caller)
            if ambiguous and is_prod:
                state["ambiguous"].add(f"F2 review ambiguous re-export for {name}: matches {', '.join(sorted(ambiguous))}")

        if is_prod and name in all_variants:
            for span in msg.get("spans", []):
                if span.get("is_primary"):
                    state["sites"][Path(span["file_name"])].add((span["byte_start"], name, caller))

    expected = required_built if required_built is not None else set(callers)
    if finished != [True] * expected_builds or not expected.issubset(built):
        raise Refusal("BOUNDARY-REFERENCES", "F2 incomplete production reference check")
    if missing := set(required_bins) - built_bins:
        targets = ", ".join(sorted(name for _, name in missing))
        raise Refusal("BOUNDARY-REFERENCES", f"F2 missing production binary artifacts: {targets}")


def _finalize(catalogs, state, *, services, root=None, include_unobserved=True):
    all_variants = {k: v for cat in catalogs.values() for k, v in cat.get("variants", {}).items()}
    variant_uses(state["sites"], all_variants, state["uses"], root=root)
    for name in sorted(state["uses"]):
        print("F2 use", name, *sorted(state["uses"][name]))
    problems = single_side(state["uses"])
    if include_unobserved:
        for _, _, blocking, line in classify_unobserved(
            catalogs, state["uses"], state["nonprod_uses"], state["prod_features"], state["trait_impls"],
            services=services
        ):
            print(line)
            if blocking:
                problems.append(line)
    problems.extend(sorted(state["ambiguous"]))
    problems.extend(sorted(state["unknown"]))
    return problems


def observations(rows, callers, shared, macros=None, variants=None, *,
                 allowed_targets=None, dep_renames=None, root=None,
                 required_built=None, check_unobserved=True):
    catalogs = _normalize_catalogs(shared, macros=macros, variants=variants)
    state = {"uses": defaultdict(set), "nonprod_uses": defaultdict(set), "sites": defaultdict(set),
             "unknown": set(), "ambiguous": set(), "prod_features": defaultdict(set),
             "trait_impls": defaultdict(set)}
    _collect_stream(rows, callers, catalogs, state, allowed_targets=allowed_targets,
                    dep_renames=dep_renames, root=root, required_built=required_built)
    has_exports = any(cat["exports"] for cat in catalogs.values())
    if not state["uses"] and not state["unknown"] and not state["ambiguous"] and not has_exports:
        raise Refusal("BOUNDARY-REFERENCES", "F2 incomplete production reference check")
    return _finalize(catalogs, state, services=set(callers.values()), root=root, include_unobserved=check_unobserved)


def check(packages, docs, tmp, workspace=None):
    shared = {name: library(pkg) for name, pkg in packages.items() if facts(pkg)["side"] == "shared"}
    if not shared:
        return []
    catalogs = {}
    for name, owner in sorted(shared.items()):
        if not owner or name not in docs:
            raise Refusal("BOUNDARY-REFERENCES", f"F2 missing shared library rustdoc for {name}")
        cat = crate_catalog(rustdoc(docs[name]), workspace)
        if cat["owner"] != owner or owner in catalogs:
            raise Refusal("BOUNDARY-REFERENCES",
                          f"F2 unexpected shared library identity for {name}: {cat['owner']}")
        catalogs[owner] = cat

    # Non-workspace dependencies can introduce host units too. Always use
    # the native target so Cargo separates their artifacts and diagnostics.
    if HOST not in NATIVE_TARGETS:
        raise Refusal("BOUNDARY-REFERENCES", "F2 cannot identify the native Cargo target")
    target = NATIVE_TARGETS[HOST][0]
    if os.environ.get("CARGO_BUILD_TARGET", target) != target:
        raise Refusal("BOUNDARY-REFERENCES", f"F2 requires the native Cargo target {target}")
    artifact_root = Path(os.environ.get("CARGO_TARGET_DIR") or tmp / "target").resolve()
    env = dict(os.environ, RUSTC_WORKSPACE_WRAPPER=str(wrapper(tmp, catalogs, target)),
               CARGO_TARGET_DIR=str(artifact_root), CARGO_BUILD_BUILD_DIR=str(artifact_root))
    state = {"uses": defaultdict(set), "nonprod_uses": defaultdict(set), "sites": defaultdict(set),
             "unknown": set(), "ambiguous": set(), "prod_features": defaultdict(set),
             "trait_impls": defaultdict(set)}
    prod_active_features, all_prod_callers, prod_targets = {}, {}, {}

    cmd = [os.environ.get("CARGO", "cargo"), "+" + NIGHTLY, "check", "--locked", "--release", "--target", target]
    for side in sorted(policy(packages)["services"]):
        roots = _executable_packages(packages, side)
        plan = _cargo_bin_plan(roots, cmd, target, env, tmp / f"binary-plan-{side}.json")
        planned_bins, compile_args = plan if plan is not None else (None, None)
        graph = production_graph(packages, side, planned_bins=planned_bins)
        prod_active_features.update(graph["active_features"])
        all_prod_callers.update(graph["callers"])
        prod_targets.update(graph["allowed_targets"])
        if compile_args is None:
            compile_args = [[arg for pkg_name, bin_name in graph["bins"]
                             for arg in ("-p", pkg_name, "--bin", bin_name)]]
        with (tmp / f"references-{side}.jsonl").open("w+") as stream:
            for args in compile_args:
                run = subprocess.run(cmd + ["--message-format=json"] + args,
                                     env=env, stdout=stream, timeout=900)
                if run.returncode != 0:
                    break
            stream.seek(0)
            _collect_stream(stream, graph["callers"], catalogs, state,
                            allowed_targets=graph["allowed_targets"],
                            dep_renames=graph["dep_renames"],
                            required_built=graph["required_built"], required_bins=graph["required_bins"],
                            expected_features=graph["expected_features"],
                            native_target=target, artifact_root=artifact_root, planned_bins=planned_bins,
                            expected_builds=len(compile_args))
            run.check_returncode()

    if any(not state["uses"].get(f"{owner}::{rel}") for owner, cat in catalogs.items() for rel in cat["exports"]):
        nonprod = nonproduction_references(packages, catalogs, prod_active_features, all_prod_callers, prod_targets)
        for full, sides in nonprod.items():
            state["nonprod_uses"][full].update(sides)
    return _finalize(catalogs, state, services=set(policy(packages)["services"]), include_unobserved=True)
