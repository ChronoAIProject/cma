"""Apply the same proof obligation rules to every compiler inventory."""

from dataclasses import dataclass
from hashlib import sha256

from refusals import require

UNMARKED = "unmarked"
OPEN = "stated, proof open"
BLOCKED = "cannot be stated in this tool"
PROVED = "proved"
CLAIM = "statement"
WRAPPER = "proved by core"
EXEMPT = "no decision"
PENDING = {OPEN, BLOCKED}
CLOSED = {PROVED, CLAIM, WRAPPER, EXEMPT}
STATUSES = {UNMARKED} | PENDING | CLOSED


@dataclass(frozen=True)
class MarkedItem:
    status: str
    reason: str
    fingerprint: str
    file: str
    line: int
    known_open: bool = False


def counts(items):
    return {
        "unmarked": sum(item.status == UNMARKED for item in items.values()),
        "open": sum(item.status == OPEN for item in items.values()),
        # A legacy open obligation can also lack a marker. Count that function once.
        "unproved": sum(item.status == UNMARKED or item.status in PENDING or item.known_open
                        for item in items.values()),
    }


def compare(crate, before, after, *, accepted, library_boundaries=None):
    prior = counts(before)
    current = counts(after)
    errors, review, changes = [], [], []
    confirmed = {}
    for name, row in sorted((library_boundaries or {}).items()):
        item = after.get(name)
        if (item and item.status == BLOCKED and item.file == row["file"]
                and item.reason == row["reason"]
                and sha256(item.fingerprint.encode("utf-8")).hexdigest() == row["fingerprint"]):
            confirmed[name] = row
        else:
            errors.append(("ACCEPT-REVIEW", f"{crate} {name}: reviewed library boundary does not match the compiled blocked row"))
    for name, item in sorted(after.items()):
        require(item.status in STATUSES, "INV-MARKER", f"{crate} {name}: invalid status {item.status!r}")
        old = before.get(name)
        changed = not old or (old.status, old.reason, old.fingerprint) != (item.status, item.reason, item.fingerprint)
        if changed:
            changes.append({"function": name, "old": old.status if old else "", "new": item.status,
                            "file": item.file, "line": item.line})
        if item.status in PENDING | {EXEMPT} and not item.reason.strip():
            errors.append(("INV-MARKER", f"{crate} {name}: document the reason for {item.status}"))
        elif accepted and item.status not in CLOSED and name not in confirmed:
            errors.append(("ACCEPT-OPEN", f"{crate} {name}: accepted package contains {item.status}"))
        elif changed and item.status == UNMARKED:
            errors.append(("INV-UNMARKED", f"{crate} {name}: {'changed' if old else 'new'} function is unmarked"))
        elif not old and item.status in PENDING:
            errors.append(("INV-NEW-OPEN", f"{crate} {name}: new functions need a rule or exemption"))
        elif old and not old.known_open and item.status in PENDING:
            if old.status in CLOSED:
                errors.append(("INV-NEW-OPEN", f"{crate} {name}: previously closed function became {item.status}"))
            elif item.status == OPEN and old.status != OPEN:
                errors.append(("INV-NEW-OPEN", f"{crate} {name}: existing function became explicitly open"))
        if old and changed and item.status in PENDING:
            kind = ("unmarked to blocked" if old.status == UNMARKED and item.status == BLOCKED
                    else "open or blocked decision")
            review.append({"code": "RULE-UNPROVED", "label": "proof-rule-change", "crate": crate,
                           "function": name, "kind": kind,
                           "old": f"{old.status}: {old.reason}", "new": f"{item.status}: {item.reason}",
                           "file": item.file, "line": item.line})
    # Acceptance still needs the actual verification of every claimed item.
    for metric in ("unmarked", "open", "unproved"):
        if current[metric] > prior[metric]:
            errors.append(("INV-COUNT", f"{crate}: {metric} functions increased from {prior[metric]} to {current[metric]}"))
    return {"before": prior, "after": current, "changes": changes, "review": review, "errors": errors,
            "confirmed_blocked": list(confirmed.values())}
