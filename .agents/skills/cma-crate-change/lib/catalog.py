"""Discover verification inputs by owner, and check the accepted crate list."""

from audit import require, table

ACCEPTED = ["crate", "boundary-test", "proved", "models"]
ORIGINAL = "function file lines decision status reason predicate client control category".split()
PRIOR = [key for key in ORIGINAL if key != "lines"] + ["crates", "kind"]
COVERAGE = PRIOR[:-1] + ["boundary", "kind"]


def coverage(crate):
    path = crate / "formal/coverage.tsv"
    rows = table(path)
    require(rows and list(rows[0]) in (COVERAGE, PRIOR, ORIGINAL + ["crates", "kind"]), "TABLE-FORMAT", f"invalid header in {path}")
    require(rows and all(row["crates"] == crate.name for row in rows),
            "TABLE-OWNER", f"{path} must cover exactly {crate.name}")
    return rows


def compare_logic(path, rows):
    # The original independent inventory predates the two ownership/classification fields.
    reference = table(path)
    if reference and list(reference[0]) == ORIGINAL:
        keys = [key for key in ORIGINAL if key != "lines"]
        reference = sorted(({key: r[key] for key in keys} for r in reference), key=lambda r: r["function"])
        rows = sorted(({key: r[key] for key in keys} for r in rows), key=lambda r: r["function"])
    require(reference == rows, "TABLE-LOGIC", "coverage and logic tables differ")
