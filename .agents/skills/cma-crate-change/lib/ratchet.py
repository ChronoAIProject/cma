"""Apply the same proof obligation rules to every compiler inventory."""

from collections import Counter
from dataclasses import dataclass

from refusals import require

UNMARKED = "unmarked"
OPEN = "stated, proof open"
BLOCKED = "cannot be stated in this tool"
PROVED = "proved"
CLAIM = "statement"
WRAPPER = "proved by core"
EXEMPT = "no decision"
PENDING = {OPEN, BLOCKED}
STATUSES = {UNMARKED, OPEN, BLOCKED, PROVED, CLAIM, WRAPPER, EXEMPT}


@dataclass(frozen=True)
class MarkedItem:
    status: str
    reason: str
    fingerprint: str
    file: str
    line: int
    known_open: bool = False


def counts(items):
    statuses = Counter(item.status for item in items.values())
    return {"unmarked": statuses[UNMARKED], "open": sum(item.status in PENDING or item.known_open for item in items.values())}


def compare(crate, before, after, *, accepted):
    prior = counts(before)
    current = counts(after)
    errors, review, changes = [], [], []
    for name, item in sorted(after.items()):
        require(item.status in STATUSES, "INV-MARKER", f"{crate} {name}: invalid status {item.status!r}")
        old = before.get(name)
        changed = not old or (old.status, old.reason, old.fingerprint) != (item.status, item.reason, item.fingerprint)
        if changed:
            changes.append({"function": name, "old": old.status if old else "", "new": item.status,
                            "file": item.file, "line": item.line})
        if item.status in PENDING | {EXEMPT} and not item.reason.strip():
            errors.append(("INV-MARKER", f"{crate} {name}: document the reason for {item.status}"))
        elif accepted and item.status not in {PROVED, CLAIM, WRAPPER, EXEMPT}:
            errors.append(("ACCEPT-OPEN", f"{crate} {name}: accepted package contains {item.status}"))
        elif changed and item.status == UNMARKED:
            errors.append(("INV-UNMARKED", f"{crate} {name}: {'changed' if old else 'new'} function is unmarked"))
        elif not old and item.status in PENDING:
            errors.append(("INV-NEW-OPEN", f"{crate} {name}: new functions need a rule or exemption"))
        elif changed and item.status in PENDING:
            review.append({"code": "RULE-UNPROVED", "label": "proof-rule-change", "crate": crate,
                           "function": name, "kind": "open or blocked decision",
                           "old": f"{old.status}: {old.reason}", "new": f"{item.status}: {item.reason}",
                           "file": item.file, "line": item.line})
    # Acceptance still needs the actual verification of every claimed item.
    for metric in prior:
        if current[metric] > prior[metric]:
            errors.append(("INV-COUNT", f"{crate}: {metric} functions increased from {prior[metric]} to {current[metric]}"))
    return {"before": prior, "after": current, "changes": changes, "review": review, "errors": errors}
