"""Derive coverage from compiler items, source markers and registered assertions."""
import csv
import difflib
import errno
import io
import os
from pathlib import Path
import re
import stat
import sys
import tempfile

from audit import BLOCKED, CLAIM, OPEN, WRAPPER, require, success_names, table
from catalog import COVERAGE, coverage_directory, has_coverage
from refusals import Refusal, collect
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


def generate(crate, inventory, partial=False, inherited=frozenset(), allow_unmarked=False, *, package_name, refusals=None, claims=None):
    registrations = {}
    if claims is None:
        claims = assertions(crate / "formal/client")
    for key, claim in claims.items():
        if claim.scope != "function":
            continue
        registrations.setdefault(claim.predicate, []).append((key, claim.client, claim.test))
    declared = {}
    with collect(refusals):
        declared = obligations(crate)
    if not partial:
        stale = declared.keys() - inventory.functions.keys()
        with collect(refusals):
            require(not stale, "INV-UNLISTED", f"function inventory mismatch: extra obligations {sorted(stale)}")
    rows = []
    for name, fn in sorted(inventory.functions.items()):
        with collect(refusals):
            rows.append(function_row(crate, name, fn, declared.get(name), registrations,
                                     allow_unmarked or name in inherited, package_name, refusals))
    lookup = {row["function"]: row for row in rows}
    for row in rows:
        if row["status"] == WRAPPER:
            core = lookup.get(row["predicate"])
            if core:
                row["client"] = core["client"]
                row["boundary"] = core["boundary"]
            elif not partial:
                with collect(refusals):
                    require(False, "PROOF-CLAIM", "missing core for " + row["function"])
    return rows


def function_row(crate, name, fn, saved, registrations, allow_unmarked, package_name, refusals):
    tags, marked = marker(fn)
    rules = [line.strip() for line in fn.docs.splitlines()
             if line.strip().startswith(("Rule —", "Projection —"))]
    require(len(tags) + bool(fn.statement) == 1 or (not marked and allow_unmarked),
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
        with collect(refusals):
            require(saved["kind"] == kind and saved["status"] == status,
                    "INV-MARKER", "obligation data conflicts with the source marker for " + name)
        if fn.statement:
            with collect(refusals):
                require(not rules or saved["decision"] == rule, "INV-MARKER",
                        "obligation rule conflicts with the source marker for " + name)
        else:
            with collect(refusals):
                require(fn.expansion or saved["decision"] == rule, "INV-MARKER",
                        "obligation rule conflicts with the source marker for " + name)
            with collect(refusals):
                require(len(fields) != 3 or (saved["reason"], saved["category"]) == (reason, category),
                        "INV-MARKER", "obligation reason conflicts with the source marker for " + name)
        if status in (OPEN, WRAPPER):
            with collect(refusals):
                require(predicate == saved["link"], "INV-MARKER",
                        "obligation link conflicts with the source marker for " + name)
        elif status == BLOCKED:
            with collect(refusals):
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
            preferred = [m for m in matches if m[0] == saved["link"]]
            if refusals is not None and not preferred and len(matches) == 1:
                refusals.append(Refusal("INV-MARKER", "obligation client conflicts with the registration for " + name))
            else:
                matches = preferred
        require(len(matches) == 1, "PROOF-CLIENT", "missing or ambiguous client assertion for " + name)
        control, client, boundary = matches[0]
    return dict(function=name, file=fn.file, decision=rule, status=status, reason=reason,
                predicate=predicate, client=client, control=control, category=category,
                crates=package_name, kind=kind, boundary=boundary)


def confirmed(rows, result, inventory=None):
    passed = success_names(result, inventory)
    for row in rows:
        if row["status"] == CLAIM:
            fn = inventory.functions[row["function"]] if inventory else None
            require(((fn.proof_name or row["function"]) if fn else row["function"]) in passed, "PROOF-MISSING", "missing successful Verus check " + row["function"])
            row["status"] = "proved"


def render(rows):
    buffer = io.StringIO()
    writer = csv.DictWriter(buffer, fieldnames=COVERAGE, delimiter="\t", lineterminator="\n")
    writer.writeheader()
    records = [buffer.getvalue()]
    for row in rows:
        buffer.seek(0)
        buffer.truncate()
        writer.writerow(row)
        record = buffer.getvalue()
        # Quote an empty final field to avoid trailing whitespace in Git diffs.
        # Checking the record ending preserves tabs inside quoted multiline fields.
        if record.endswith("\t\n"):
            record = record[:-1] + '""\n'
        records.append(record)
    return "".join(records)


def compare(crate, rows, static=False, *, package_name, root):
    path = crate / "formal/coverage.tsv"
    actual = path.read_bytes().decode() if has_coverage(crate) else ""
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
    replace_many([(crate, rows)])


def _prepare_directory(directory, create, created):
    if create:
        try:
            directory.mkdir()
        except FileExistsError:
            if not directory.is_dir():
                raise
        else:
            created.append(directory)
    elif not stat.S_ISDIR(directory.lstat().st_mode) and not directory.is_dir():
        raise NotADirectoryError(errno.ENOTDIR, os.strerror(errno.ENOTDIR), directory)


def _table_version(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    if stat.S_ISDIR(info.st_mode):
        raise IsADirectoryError(errno.EISDIR, os.strerror(errno.EISDIR), path)
    if not stat.S_ISREG(info.st_mode):
        raise OSError(errno.EINVAL, "Coverage destination must be a regular file", path)
    # Linking the backup changes the link count and ctime, which we ignore.
    return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns


def _discard_temporary(path, remove, error):
    try:
        remove()
    except FileNotFoundError:
        pass
    except OSError as cleanup_error:
        message = f"Could not remove temporary coverage path {path}: {cleanup_error}"
        if error is not None:
            error.add_note(message)
            print(message, file=sys.stderr)
        return message


def _require_same_destination(requested, resolved):
    require(requested.parent.resolve(strict=True) == resolved.parent, "TABLE-LOCATION",
            f"Coverage directory {requested.parent} changed during publication")


def replace_many(tables, *, create_formal=False, validate_staged=None, package_dirs=()):
    """Stage all tables, then replace each file and attempt rollback on failure."""
    contents = {}
    for crate, rows in tables:
        path = crate / "formal/coverage.tsv"
        require(path not in contents, "TABLE-LOCATION", f"Duplicate coverage destination {path}")
        require(all(r["status"] != CLAIM for r in rows), "PROOF-MISSING", "unverified table")
        contents[path] = render(rows)

    staged, originals, versions = {}, {}, {}
    destination_dirs = set()
    requested_paths = {}
    created, attempted, replaced = [], [], []
    cleanup_errors = []
    error = None
    try:
        for requested, text in contents.items():
            _prepare_directory(requested.parent, create_formal, created)
            directory = coverage_directory(requested.parent.parent, package_dirs=package_dirs)
            # Every table has the same filename, so the directory identifies the destination.
            info = directory.stat()
            identity = (info.st_dev, info.st_ino)
            require(identity not in destination_dirs, "TABLE-LOCATION", f"Duplicate coverage destination {requested}")
            destination_dirs.add(identity)
            path = directory / requested.name
            requested_paths[path] = requested
            previous = _table_version(path)
            with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".coverage-", delete=False,
                                             mode="w", encoding="utf-8") as out:
                temporary = staged[path] = Path(out.name)
                out.write(text)
            temporary.chmod(0o644)
            versions[path] = previous, _table_version(temporary)
            if previous is not None:
                original = temporary.with_name(temporary.name + ".original")
                # Keep the original file, including its metadata, until the batch succeeds.
                try:
                    os.link(path, original)
                    originals[path] = original
                except BaseException as failure:
                    # The link can finish before Python delivers an interrupt.
                    # Clean up only a backup whose identity we can confirm.
                    if not isinstance(failure, FileExistsError):
                        try:
                            if _table_version(original) == previous:
                                originals[path] = original
                        except OSError as inspection_error:
                            message = f"Could not inspect possible coverage backup {original}: {inspection_error}"
                            failure.add_note(message)
                            print(message, file=sys.stderr)
                    raise
                if _table_version(original) != previous:
                    raise OSError(errno.EBUSY, "Coverage destination changed during staging", path)
        if validate_staged is not None:
            validate_staged(staged)
        for path, temporary in staged.items():
            _require_same_destination(requested_paths[path], path)
            previous, replacement = versions[path]
            if _table_version(path) != previous or _table_version(temporary) != replacement:
                raise OSError(errno.EBUSY, "Coverage file changed during staging", path)
            attempted.append(path)
            os.replace(temporary, path)
            replaced.append(path)
        for path, requested in requested_paths.items():
            _require_same_destination(requested, path)
    except BaseException as failure:
        error = failure
        for path in replaced:
            del staged[path]
        for path in reversed(attempted):
            previous, replacement = versions[path]
            original = originals.get(path)
            try:
                # A rename can finish before Python reports the failure.
                # Inspect the destination to distinguish our two file versions.
                found = _table_version(path)
                if found == previous:
                    continue
                if found != replacement:
                    raise OSError(errno.EBUSY, "Coverage destination changed during publication", path)
                staged.pop(path, None)
                if original is None:
                    path.unlink(missing_ok=True)
                else:
                    if _table_version(original) != previous:
                        raise OSError(errno.EBUSY, "Coverage backup changed during publication", original)
                    os.replace(original, path)
            except OSError as restore_error:
                message = f"Could not confirm restoration of {path}: {restore_error}"
                if original is not None:
                    # Keep the backup out of cleanup if restoration could not be confirmed.
                    originals.pop(path)
                    message += f" (recovery backup path {original})"
                failure.add_note(message)
                print(message, file=sys.stderr)
        raise
    else:
        staged.clear()
    finally:
        for path in (*staged.values(), *originals.values()):
            if message := _discard_temporary(path, path.unlink, error):
                cleanup_errors.append(message)
        if error is not None:
            for directory in reversed(created):
                _discard_temporary(directory, directory.rmdir, error)

    if cleanup_errors:
        published = "\n".join(str(path) for path in contents)
        raise OSError("\n".join([f"Backup cleanup failed after publishing these coverage tables.\n{published}",
                                 *cleanup_errors]))

    for path in contents:
        print("Wrote", path)
