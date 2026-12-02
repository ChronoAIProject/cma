"""Load strictly versioned switch metadata from the fixed catalog directory."""

import json
import re
from dataclasses import dataclass
from pathlib import Path

from jsonschema import Draft202012Validator

CATALOG = Path("config/switch-registry")
SHARD = re.compile(r"[a-z][a-z0-9-]{0,63}\.json")
SOURCE_PATH = re.compile(r"(?:api/|web/|\.github/)[A-Za-z0-9_./-]+")
SCHEMA_VERSION = 2


class InvalidRegistry(ValueError):
    pass


@dataclass(frozen=True)
class Registry:
    version: int
    entries: dict
    mappings: tuple
    other_inputs: frozenset


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise InvalidRegistry("duplicate JSON property")
        result[key] = value
    return result


def read_json(file):
    if file.is_symlink() or not file.is_file():
        raise InvalidRegistry("catalog files must be regular files")
    if file.stat().st_size > 512 * 1024:
        raise InvalidRegistry("catalog file exceeds byte limit")
    raw = file.read_bytes()
    if len(raw.splitlines()) >= 500:
        raise InvalidRegistry("catalog file must have fewer than 500 lines")
    try:
        return json.loads(raw, object_pairs_hook=unique_object)
    except (ValueError, UnicodeError):
        raise InvalidRegistry(
            "catalog JSON is invalid or contains duplicate properties"
        ) from None


def validate_schema(schema, keyword, instance):
    validator = Draft202012Validator(
        {"$defs": schema["$defs"], "$ref": f"#/$defs/{keyword}"}
    )
    errors = sorted(
        validator.iter_errors(instance), key=lambda error: tuple(map(str, error.path))
    )
    if errors:
        # Validation errors can echo input values and unrecognized properties.
        raise InvalidRegistry(f"catalog {keyword} does not match its schema")


def check_site(root, site):
    path = site["path"]
    relative = Path(path)
    if (
        not SOURCE_PATH.fullmatch(path)
        or ".." in relative.parts
        or any(part.startswith(".") and part != ".github" for part in relative.parts)
    ):
        raise InvalidRegistry("invalid source path")
    file = root / relative
    if (
        file.is_symlink()
        or not file.is_file()
        or not file.resolve().is_relative_to(root)
    ):
        raise InvalidRegistry("catalog points outside checked source")


def verify_activation(row):
    activation = row.get("activation_class")
    defaults = row.get("environment_defaults")
    eligibility = row.get("runtime_eligibility")
    if activation == "planned_only" and row["expiry_policy"] not in {
        "not_supported",
        "manual_recovery",
    }:
        raise InvalidRegistry("planned-only switch cannot restore through expiry")
    if activation == "lifecycle_external" and (
        row["owner_role"] != "configuration-controller" or defaults is not None
    ):
        raise InvalidRegistry("external lifecycle switch must retain external defaults")
    if defaults is not None and (
        activation is None
        or row["status"] != "active"
        or row["kind"] != "bool"
        or row["default"].get("literal") is not False
        or not defaults.keys() <= set(row["supported_environments"])
    ):
        raise InvalidRegistry("environment defaults require an active rollout boolean")
    if defaults and defaults["staging"] and activation != "reversible":
        raise InvalidRegistry("staging default on requires reversible activation")
    if eligibility is not None and (
        activation != "reversible"
        or defaults is None
        or row["owner_role"] != "application"
        or row["service"] not in {"agent_manager", "event_gateway"}
        or row["lifecycle"] not in {"startup", "runtime"}
        or row["rollback_class"] not in {"restore_input", "preserve_durable_state"}
    ):
        raise InvalidRegistry(
            "runtime eligibility requires a reversible application switch"
        )
    if defaults and defaults["staging"] and eligibility is None:
        raise InvalidRegistry("staging default on requires runtime qualification")


def verify_entry(root, row):
    expected = f"{row['service']}:{row['key']}"
    if row["id"] != expected:
        raise InvalidRegistry("entry ID differs from service and key")
    verify_activation(row)
    if row["status"] == "retired":
        if row["read_sites"]:
            raise InvalidRegistry("retired entry declares production reads")
        return
    for site in (row["definition"], *row["read_sites"]):
        check_site(root, site)
    if "default_test" in row:
        check_site(root, row["default_test"])
    if row["status"] == "compat_only" and not row.get("compatibility"):
        raise InvalidRegistry("compatibility-only entry has no scoped evidence")
    if row["exposure"] == "protected" and (
        row["allowed_values"] is not None or row["default"].get("literal") is not None
    ):
        raise InvalidRegistry(
            "protected entries may contain only type and presence metadata"
        )
    if (
        "parent_key" in row
        and row["key"] != f"{row['parent_key']}.{row['member_path']}"
    ):
        raise InvalidRegistry(
            "policy member key differs from its parent and member path"
        )
    if row.get("runtime_policy") and row["lifecycle"] != "runtime":
        raise InvalidRegistry("runtime policy metadata requires runtime lifecycle")


def load(root):
    root = root.resolve()
    catalog = root / CATALOG
    if catalog.is_symlink() or catalog.parent.is_symlink():
        raise InvalidRegistry("catalog directory must be checked in")
    index = read_json(catalog / "index.json")
    if (
        not isinstance(index, dict)
        or set(index) != {"schema_version", "registry_version", "entries"}
        or type(index["schema_version"]) is not int
        or index["schema_version"] != SCHEMA_VERSION
        or type(index["registry_version"]) is not int
        or index["registry_version"] < 1
        or index["entries"] != "entries"
    ):
        raise InvalidRegistry("unsupported switch registry index")
    schema = read_json(catalog / "schema.json")
    try:
        Draft202012Validator.check_schema(schema)
    except ValueError:
        raise InvalidRegistry("catalog schema is invalid") from None
    shards = catalog / index["entries"]
    if shards.is_symlink() or not shards.is_dir():
        raise InvalidRegistry("invalid catalog shard directory")
    if {item.name for item in catalog.iterdir()} != {
        "index.json",
        "schema.json",
        "entries",
    }:
        raise InvalidRegistry("unexpected catalog file")
    entries, mappings = {}, []
    other_inputs = set()
    ids = set()
    for file in sorted(shards.iterdir()):
        if not SHARD.fullmatch(file.name):
            raise InvalidRegistry("invalid catalog shard name")
        data = read_json(file)
        validate_schema(schema, "shard", data)
        for row in data["entries"]:
            key = row["key"]
            if key in entries or row["id"] in ids:
                raise InvalidRegistry(f"duplicate catalog key {key}")
            verify_entry(root, row)
            entries[key] = row
            ids.add(row["id"])
        for record in data.get("other_inputs", []):
            check_site(root, record["site"])
            site = record["site"]
            identity = (site["path"], site["symbol"], record["key"])
            if identity in other_inputs:
                raise InvalidRegistry("duplicate non-switch input classification")
            other_inputs.add(identity)
        for mapping in data.get("mappings", []):
            check_site(root, mapping["site"])
            mappings.append(mapping)
    if not entries:
        raise InvalidRegistry("empty switch registry")
    for key, row in entries.items():
        if "parent_key" in row and (
            row["parent_key"] not in entries
            or entries[row["parent_key"]]["kind"] != "policy"
        ):
            raise InvalidRegistry(f"{key}: missing policy parent")
        if key in row["dependencies"] or set(row["dependencies"]) - entries.keys():
            raise InvalidRegistry(f"{key}: invalid switch dependency")
    return Registry(
        index["registry_version"], entries, tuple(mappings), frozenset(other_inputs)
    )
