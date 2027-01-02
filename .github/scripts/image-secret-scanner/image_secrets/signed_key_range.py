"""Re-open exact signed format ranges in ELF files and regular ar members."""

import json
import struct
from urllib.parse import unquote_to_bytes

from . import elf_constants, reviewed_literals
from .binary_view import TEXT_BYTES
from .common import digest_bytes
from .gate import KEY_MARKER_VIEW_RULE
from .key_material import binary_key_spans
from .package_evidence import require
from .signed_key_range_pins import PACKAGE, PINS

FIELD = "signed_key_range"
RULE = KEY_MARKER_VIEW_RULE
MAX_FILE = 16 * 1024 * 1024
MAX_RANGE = 32 * 1024


def digest_path(path):
    return "path-sha256:" + digest_bytes(path.encode("utf-8", "surrogatepass"))


def pin_for(row):
    member = row["member"]
    return PINS.get((row["path"], member["locator"] if member else None))


def validate(row, package, *, portable):
    pin = pin_for(row)
    require(portable and row["component"] == "runtime-omarchy" and row["platform"] == "linux/amd64"
            and pin is not None and package == PACKAGE and row["member"] == pin["member"]
            and row["file_sha256"] == pin["outer_sha256"] and row["occurrences"] == 1
            and row["ownership"] == {"mtree_sha256": pin["mtree_sha256"]})
    require(row["package_member"] == {"locator": pin["package_member_locator"], "path": ["decoded", row["path"]],
                                       "type": "regular", "sha256": pin["outer_sha256"]})
    claims = row[FIELD]
    require(isinstance(claims, list)
            and all(isinstance(claim, dict) and type(claim.get("offset")) is int
                    and type(claim.get("size")) is int for claim in claims)
            and claims == [claim for claim, _ in pin["matches"]])
    return {claim["candidate_sha256"] for claim in claims}


def proof_digest(claim):
    return digest_bytes(json.dumps(claim, sort_keys=True, separators=(",", ":")).encode())


def readonly_sections(data, start, end):
    """ET_REL objects can span read-only strings and bounded alignment padding."""
    if (len(data) < 64 or data[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", data, 16) != (1, 62)):
        return False
    table, = struct.unpack_from("<Q", data, 40)
    width, count = struct.unpack_from("<HH", data, 58)
    if width != 64 or not 0 < count <= 4096 or not 64 <= table <= len(data) - width * count:
        return False
    selected = []
    for index in range(count):
        _, kind, flags, _, offset, size = struct.unpack_from("<IIQQQQ", data, table + width * index)
        left, right = max(start, offset), min(end, offset + size)
        if kind == 8 or left >= right:
            continue
        if kind != 1 or flags & 7 != 2 or offset + size > len(data):
            return False
        selected.append((left, right))
    first = True
    for left, right in sorted(selected):
        if left < start or (left != start and (first or left - start > 7
                                                or any(data[start:left]))):
            return False
        first = False
        start = right
    return not first and start == end


def projected_range(view, steps):
    if not steps:
        return view
    result = bytearray()
    cursor = 0
    for start, stop, kind in steps:
        result.extend(view[cursor:start])
        if kind == "hex":
            result.extend(bytes.fromhex(view[start:stop].decode("ascii")))
        elif kind == "percent":
            result.extend(unquote_to_bytes(view[start:stop]))
        cursor = stop
    result.extend(view[cursor:])
    return bytes(result)


def verify(path, metadata, row):
    pin = pin_for(row)
    if (pin is None or row["member"] != pin["member"] or row["file_sha256"] != pin["outer_sha256"]
            or row["package_sha256"] != PACKAGE["artifact_sha256"]
            or row[FIELD] != [claim for claim, _ in pin["matches"]] or not 0 < path.stat().st_size <= MAX_FILE):
        return {}
    data = path.read_bytes()
    expected = pin["member"]["sha256"] if pin["member"] else pin["outer_sha256"]
    if (digest_bytes(data) != expected or next(binary_key_spans(data), None) is not None
            or not reviewed_literals.encoded_material_absent(data)):
        return {}
    verified = {}
    rendered = data.translate(TEXT_BYTES)
    meta_view = metadata.translate(TEXT_BYTES)
    for claim, steps in pin["matches"]:
        start, size = claim["offset"], claim["size"]
        end = start + size
        if not 0 <= start < end <= len(data) or size > MAX_RANGE:
            continue
        if pin["member"] is not None:
            readonly = readonly_sections(data, start, end)
        else:
            readonly = elf_constants.address_of(elf_constants.load_segments(data), start, size, (4,)) is not None
        raw, view = data[start:end], rendered[start:end]
        if (readonly and digest_bytes(raw) == claim["sha256"] and digest_bytes(view) == claim["projection_sha256"]
                and data.find(raw) == start and data.find(raw, start + 1) < 0
                and rendered.find(view) == start and rendered.find(view, start + 1) < 0
                and raw not in metadata and view not in meta_view
                and digest_bytes(projected_range(view, steps)) == claim["candidate_sha256"]):
            verified[claim["candidate_sha256"]] = claim
    return verified


def receipt_valid(evidence, archive_digest):
    proof = evidence[FIELD]
    pin = PINS.get((proof["public_path"], evidence["member"]))
    if pin is None or evidence["package"] != PACKAGE:
        return False
    member = pin["member"]
    path = "!".join([proof["public_path"], *member["path"]]) if member else proof["public_path"]
    receipt = {key: proof[key] for key in ("offset", "size", "sha256", "projection_sha256", "candidate_sha256")}
    database = evidence.get("current_owner", {}).get("pacman", {})
    return (type(receipt["offset"]) is int and type(receipt["size"]) is int
            and any(receipt == row for row, _ in pin["matches"])
            and evidence["candidate_sha256"] == receipt["candidate_sha256"]
            and evidence["proof_sha256"] == proof_digest(receipt)
            and proof["archive_sha256"] == archive_digest
            and all(proof[key] == evidence[key] for key in ("image_config", "image_manifest", "finding_id"))
            and evidence["path_digest"] == digest_path(path)
            and evidence["outer_path_digest"] == digest_path(proof["public_path"])
            and evidence["outer_file_sha256"] == pin["outer_sha256"]
            and evidence["file_sha256"] == (member["sha256"] if member else pin["outer_sha256"])
            and evidence["package_member"] == {"locator": pin["package_member_locator"],
                                               "path_digest": digest_path("decoded!" + proof["public_path"]),
                                               "type": "regular", "sha256": pin["outer_sha256"]}
            and database.keys() == {"desc", "files", "mtree"}
            and database["mtree"]["sha256"] == pin["mtree_sha256"]
            and all(record["layer"] == evidence["layer"] for record in database.values()))
