"""Stable diagnostic identifiers and their contributor-facing remedies."""

import csv
from contextlib import contextmanager
from pathlib import Path
import subprocess

CATALOG = Path(__file__).resolve().parents[1] / "data/refusals.tsv"


class Refusal(ValueError):
    def __init__(self, code, detail, **fields):
        super().__init__(detail)
        self.code = code
        self.fields = fields


def require(ok, code, detail):
    if not ok:
        raise Refusal(code, detail)


@contextmanager
def collect(refusals):
    """Collect an independent refusal only when a diagnostic supplies a sink."""
    try:
        yield
    except Refusal as error:
        if refusals is None:
            raise
        refusals.append(error)


def entries():
    with CATALOG.open(encoding="utf-8", newline="") as source:
        rows = list(csv.DictReader(source, delimiter="\t"))
    result = {row["code"]: row for row in rows}
    if len(result) != len(rows) or any(not all(row[key] for key in ("code", "meaning", "fix")) for row in rows):
        raise ValueError("Invalid refusal catalog")
    return result


def fixes():
    return {code: row["fix"] for code, row in entries().items()}


def manual():
    lines = ["| Code | Meaning | What to do |", "|---|---|---|"]
    for row in entries().values():
        meaning = row["meaning"].replace("|", "\\|")
        fix = row["fix"].replace("|", "\\|")
        lines.append(f"| `{row['code']}` | {meaning} | {fix} |")
    return "\n".join(lines)


def diagnostic(error):
    if isinstance(error, Refusal):
        code = error.code
    elif isinstance(error, subprocess.TimeoutExpired):
        code = "TOOL-TIMEOUT"
    elif isinstance(error, subprocess.CalledProcessError):
        code = "TOOL-FAILED"
    elif isinstance(error, OSError):
        code = "INPUT-MISSING"
    elif isinstance(error, (ValueError, KeyError, TypeError)):
        code = "INPUT-FORMAT"
    else:
        code = "TOOL-FAILED"
    catalog = fixes()
    if code not in catalog:
        return {"code": "INPUT-FORMAT", "detail": f"Unregistered refusal code {code}: {error}",
                "fix": catalog["INPUT-FORMAT"]}
    return {"code": code, "detail": str(error), "fix": catalog[code]}


def describe(error):
    item = diagnostic(error)
    return f"[{item['code']}] {item['detail']}\n{item['fix']}"
