"""Join catalog claims with independently observed source evidence."""

from collections import defaultdict
from datetime import datetime, timezone

from ci_tracks.syntax import RUST, descendants, parse
from effective_config_scope import attributes

from . import scan_rust, scan_web, scan_workflows
from .dispatch import authority
from .dispatch_sources import source_families
from .model import SWITCH, Site
from .schema import load


# Ratchet this ceiling down toward 12 as C1-C3 retire switches. Never raise it
# to admit a new flag; retire an existing boolean in the same change instead.
MAX_ACTIVE_EG_BOOLS = 83

# Frozen C4 migration exceptions, independent of the current catalog. Remove
# keys as they are categorized or retired; new keys must never join this set.
LEGACY_UNCATEGORIZED_EG_BOOLS = frozenset({
    "CMAEG_ACCEPTED_ANSWER_RECEIPTS_ENABLED",
    "CMAEG_ACTIVITY_HISTORY_CAPTURE",
    "CMAEG_ACTIVITY_HISTORY_ENABLED",
    "CMAEG_ADVERTISE_PUBLIC_API_URL",
    "CMAEG_BINDING_PREPARATION_ENABLED",
    "CMAEG_CHANNEL_CANCEL_CREATE_ENABLED",
    "CMAEG_CHANNEL_CREATE_FENCE_REQUIRED",
    "CMAEG_CHANNEL_MUTATION_CUSTODY_ENABLED",
    "CMAEG_CHANNEL_PROFILE_REVISIONS_ENABLED",
    "CMAEG_CHANNEL_UPDATE_RECEIPTS_ENABLED",
    "CMAEG_CONSOLE_ENABLED",
    "CMAEG_CONSOLE_SHARED_SESSIONS",
    "CMAEG_CONSUMER_INTERACTIONS_ENABLED",
    "CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
    "CMAEG_CONTEXT_RETRY_ENABLED",
    "CMAEG_CUSTOM_DURABLE_EXECUTION_ENABLED",
    "CMAEG_EVENT_SIDE_MESSAGES_ENABLED",
    "CMAEG_EXTERNAL_OUTCOME_OBSERVATION_ENABLED",
    "CMAEG_LARK_CARDS_ENABLED",
    "CMAEG_LEGACY_ROUTED_RECOVERY_PACING_ENABLED",
    "CMAEG_MANAGED_TELEGRAM_SETUP_ENABLED",
    "CMAEG_MEDIA_CONTINUATIONS_ENABLED",
    "CMAEG_MEDIA_ENABLED",
    "CMAEG_NATIVE_DISCORD_AUTHORITY_REFUSED_BACKOFF_ENABLED",
    "CMAEG_NATIVE_DISCORD_DISCOVERY_ENABLED",
    "CMAEG_NATIVE_DISCORD_ENABLED",
    "CMAEG_NATIVE_DISCORD_FORWARDS_ENABLED",
    "CMAEG_NATIVE_DISCORD_RICH_CONTENT_ENABLED",
    "CMAEG_NATIVE_DISCORD_VOICE_ENABLED",
    "CMAEG_NATIVE_LARK_OUTBOUND_MEDIA_ENABLED",
    "CMAEG_NATIVE_LARK_THREAD_START_ENABLED",
    "CMAEG_NATIVE_LARK_WRITES_ENABLED",
    "CMAEG_NATIVE_MEDIA_PRESENTATIONS_ENABLED",
    "CMAEG_NATIVE_QUOTED_CONTEXT_ENABLED",
    "CMAEG_NATIVE_SPLIT_TEXT_REFS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_ALBUMS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_GENERAL_TOPIC_LIFECYCLE_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROLS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROL_EDITS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEDIA_EDITS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MEMBER_JOINS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_MESSAGE_EVENTS_WRITES_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_RECEIVED_REACTIONS_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_STRUCTURED_REPLIES_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_TOPIC_CREATION_ENABLED",
    "CMAEG_NATIVE_TELEGRAM_TOPIC_LIFECYCLE_ENABLED",
    "CMAEG_NATIVE_TYPING_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_FLOW_WRITES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_GROUPS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_GROUPS_WRITES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MEDIA_CONTROLS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_MESSAGE_EVENTS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_OUTBOUND_MEDIA_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_REACTIONS_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_TEMPLATES_ENABLED",
    "CMAEG_NATIVE_WHATSAPP_WRITES_ENABLED",
    "CMAEG_NYXID_COMMONMARK_LARK_FEISHU_DISCORD_ENABLED",
    "CMAEG_NYXID_COMMONMARK_RELAY_ENABLED",
    "CMAEG_NYXID_COMPLETE_REPLIES",
    "CMAEG_NYXID_NATIVE_MEDIA_ENABLED",
    "CMAEG_NYXID_TURN_TRACE_ENABLED",
    "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED",
    "CMAEG_OWNER_KEYS_ENABLED",
    "CMAEG_PROVIDER_EXECUTION_ATTRIBUTION_ENABLED",
    "CMAEG_PROVIDER_START_MEASUREMENT_ENABLED",
    "CMAEG_RELAY_RAW_VERIFICATION_WRITES_ENABLED",
    "CMAEG_RELAY_TELEGRAM_MEMBER_JOINS_ENABLED",
    "CMAEG_RELAY_TEXT_EDITS_ENABLED",
    "CMAEG_REPLICAS_ENABLED",
    "CMAEG_REQUEST_AUDIT_ENABLED",
    "CMAEG_ROUTED_ADMISSION_ENABLED",
    "CMAEG_ROUTED_PREPARATION_ACKNOWLEDGEMENT_ENABLED",
    "CMAEG_ROUTED_RECOVERY_ENABLED",
    "CMAEG_TELEGRAM_MEDIA_EFFECTS_ENABLED",
    "CMAEG_TELEGRAM_MESSAGE_EFFECTS_ENABLED",
    "CMAEG_THREAD_CONTRACT_WRITES_ENABLED",
    "CMAEG_WHATSAPP_INTERACTIONS_ENABLED",
    "CMAEG_WHATSAPP_TEMPLATES_ENABLED",
    "CMAEG_WORKER_CREDENTIAL_TRACKING_ENABLED",
})

# Only these existing dependency defaults survive the migration. Pin their
# dependency sets as well so an old key cannot authorize a new cascade.
LEGACY_EG_DEPENDENCY_DEFAULTS = {
    "CMAEG_CUSTOM_DURABLE_EXECUTION_ENABLED": frozenset({
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_NATIVE_DISCORD_DISCOVERY_ENABLED": frozenset({
        "CMAEG_NATIVE_DISCORD_ENABLED",
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_NATIVE_DISCORD_ENABLED": frozenset({
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_NATIVE_DISCORD_FORWARDS_ENABLED": frozenset({
        "CMAEG_NATIVE_DISCORD_ENABLED",
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_NATIVE_DISCORD_RICH_CONTENT_ENABLED": frozenset({
        "CMAEG_NATIVE_DISCORD_ENABLED",
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_NATIVE_QUOTED_CONTEXT_ENABLED": frozenset({
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
    "CMAEG_ROUTED_ADMISSION_ENABLED": frozenset({
        "CMAEG_ROUTED_RECOVERY_ENABLED",
    }),
}


def active_eg_boolean_count(entries):
    return sum(
        row["service"] == "event_gateway"
        and row["status"] == "active"
        and row["kind"] == "bool"
        for row in entries
    )


def governance_errors(registry, *, today=None):
    today = today if today is not None else datetime.now(timezone.utc).date()
    count = active_eg_boolean_count(registry.entries.values())
    if count > MAX_ACTIVE_EG_BOOLS:
        yield (
            f"event_gateway: {count} active booleans exceed ceiling {MAX_ACTIVE_EG_BOOLS}; "
            "retire an existing boolean before adding one (target ceiling: 12)"
        )
    for key, row in registry.entries.items():
        if row["status"] == "retired":
            continue
        if "expires_at" in row and row["expires_at"] < today.isoformat():
            yield f"{key}: switch expired; retire it or review its retirement deadline"
        if row["service"] != "event_gateway":
            continue
        if (
            row["status"] == "active"
            and row["kind"] == "bool"
            and "category" not in row
            and key not in LEGACY_UNCATEGORIZED_EG_BOOLS
        ):
            yield (
                f"{key}: new active Event Gateway boolean requires category; "
                "rollout/experiment requires removal_issue and expires_at"
            )
        if (
            row["default"].get("dependent_rule")
            == "enabled_when_dependencies_enabled"
            and (
                key not in LEGACY_EG_DEPENDENCY_DEFAULTS
                or set(row["dependencies"]) != LEGACY_EG_DEPENDENCY_DEFAULTS[key]
                or row["default"].get("fallback") is not True
            )
        ):
            yield f"{key}: new enabled_when_dependencies_enabled pattern is forbidden"


def at(read, reason):
    return f"{read.site.path}:{read.line}: {read.key}: {reason}"


def site_key(row):
    return Site(row["path"], row["symbol"])


def is_switch(read, registered):
    if read.key in registered:
        return True
    if read.surface in {"protected-descriptor", "rust-reference", "rust"}:
        return read.kind == "bool" or SWITCH.fullmatch(read.key) is not None
    return True


def evidence(root, registry):
    known = registry.entries.keys()
    return [
        scan_rust.scan(root, known),
        scan_web.scan(root),
        scan_workflows.scan(root, known),
    ]


def agrees(default, read):
    if read.dependencies:
        return (
            default.get("dependent_rule") == "enabled_when_dependencies_enabled"
            and default.get("fallback") is True
        )
    if "literal" in default:
        return (
            type(default["literal"]) is type(read.default)
            and default["literal"] == read.default
        )
    # Secondary build exports may inject an explicit value at an independent
    # product boundary. The reader default is still checked at its authority.
    return False


def compare(registry, scans):
    entries = registry.entries
    diagnostics = []
    observed = defaultdict(set)
    default_facts = defaultdict(set)
    used_mappings = set()
    used_other_inputs = set()
    mappings = {
        (site_key(row["site"]), row["fingerprint"]): row for row in registry.mappings
    }
    if len(mappings) != len(registry.mappings):
        diagnostics.append("duplicate dynamic switch mapping")
    families = source_families(read for scan in scans for read in scan.reads)
    for scan in scans:
        diagnostics.extend(scan.diagnostics)
        for failure in scan.unresolved:
            identifier = failure.site, failure.fingerprint
            mapping = mappings.get(identifier)
            if mapping is None:
                diagnostics.append(
                    f"{failure.site.path}:{failure.line}: unresolved switch lookup in {failure.site.symbol}"
                )
            else:
                used_mappings.add(identifier)
                if not authority(failure, mapping, families):
                    diagnostics.append(
                        f"{failure.site.path}:{failure.line}: unresolved switch lookup outside mapped dispatch"
                    )
        for read in scan.reads:
            if not is_switch(read, entries):
                continue
            row = entries.get(read.key)
            if read.test:
                if (
                    row is not None
                    and row["status"] == "retired"
                    and read.site
                    not in {site_key(site) for site in row.get("test_sites", [])}
                ):
                    diagnostics.append(
                        at(
                            read,
                            "retired key requires an exact compatibility test site",
                        )
                    )
                continue
            identity = (read.site.path, read.site.symbol, read.key)
            if (
                row is None
                and read.surface == "rust-input"
                and read.kind is None
                and identity in registry.other_inputs
            ):
                used_other_inputs.add(identity)
                continue
            supplemental = read.surface in {"parser-default", "parser-null"}
            if not supplemental:
                observed[read.key].add(read.site)
            if row is None:
                diagnostics.append(at(read, "unregistered switch"))
                continue
            if row["status"] == "retired":
                diagnostics.append(at(read, "retired switch in production source"))
                continue
            if row["status"] == "compat_only":
                permitted = {site_key(site) for site in row["compatibility"]}
                if read.site not in permitted:
                    diagnostics.append(
                        at(read, "compatibility key outside reviewed scope")
                    )
                continue
            if not supplemental and read.site not in {
                site_key(site) for site in row["read_sites"]
            }:
                diagnostics.append(at(read, "unregistered switch read site"))
            if (
                read.kind
                and read.surface not in {"docker-env", "rust-build", "workflow"}
                and read.kind != row["kind"]
            ):
                diagnostics.append(at(read, "type differs from source"))
            if read.allowed is not None and set(read.allowed) != set(
                row["allowed_values"] or []
            ):
                diagnostics.append(at(read, "allowed labels differ from source"))
            if read.runtime:
                family = row.get("runtime_policy", {})
                if (
                    family.get("service_owner"),
                    family.get("failure_policy"),
                ) != read.runtime:
                    diagnostics.append(
                        at(read, "runtime policy differs from the typed registry")
                    )
            if read.dependencies is not None and set(read.dependencies) != set(
                row["dependencies"]
            ):
                diagnostics.append(at(read, "default dependencies differ from source"))
            default_sources = row["read_contract"]["default_sources"]
            source_default = read.surface in default_sources or (
                not default_sources
                and "literal" in row["default"]
                and read.surface not in {"docker-env", "docker-arg"}
            )
            if (
                read.default is not None or read.surface == "parser-null"
            ) and source_default:
                default_facts[read.key].add(read.surface)
                if not agrees(row["default"], read):
                    diagnostics.append(at(read, "default differs from source"))
            if (
                read.surface == "protected-descriptor"
                and row["exposure"] != "protected"
            ):
                diagnostics.append(
                    at(read, "protected descriptor requires protected exposure")
                )
    for path, symbol, key in registry.other_inputs - used_other_inputs:
        diagnostics.append(
            f"{path}: {key}: stale non-switch classification in {symbol}"
        )
    for identifier, mapping in mappings.items():
        if identifier not in used_mappings:
            diagnostics.append(
                f"{identifier[0].path}: stale dynamic switch mapping in {identifier[0].symbol}"
            )
        if any(
            key not in entries or entries[key]["status"] == "retired"
            for key in mapping["keys"]
        ):
            diagnostics.append(
                f"{identifier[0].path}: dynamic mapping names an unavailable switch"
            )
    for key, row in entries.items():
        if row["status"] != "active":
            continue
        if row["read_contract"]["origin"] == "external" or (
            row["read_contract"]["origin"] == "platform" and row["kind"] != "bool"
        ):
            continue
        for site in {site_key(site) for site in row["read_sites"]} - observed[key]:
            diagnostics.append(
                f"{site.path}: {key}: stale switch read site in {site.symbol}"
            )
        if not observed[key]:
            diagnostics.append(f"{key}: catalog entry has no production observation")
        if site_key(row["definition"]) not in observed[key]:
            diagnostics.append(f"{key}: definition lacks source evidence")
        if set(row["read_contract"]["default_sources"]) - default_facts[key]:
            diagnostics.append(
                f"{key}: declared default authority has no source evidence"
            )
        if "literal" in row["default"] and not default_facts[key]:
            diagnostics.append(f"{key}: literal default lacks parser evidence")
        if (
            not row["read_contract"]["default_sources"]
            and "literal" not in row["default"]
            and "default_test" not in row
            and row["default"].get("dependent_rule")
            not in {"workflow_expression", "build_input"}
        ):
            diagnostics.append(f"{key}: missing default authority")
    return sorted(set(diagnostics))


def default_fixture_errors(root, registry):
    fixtures = {}
    for key, row in registry.entries.items():
        test = row.get("default_test")
        if test is None:
            continue
        file = root / test["path"]
        if file not in fixtures:
            if file.suffix == ".rs":
                tree = parse(file.read_bytes(), RUST)
                fixtures[file] = {
                    node.child_by_field_name("name").text.decode()
                    for node in descendants(tree)
                    if node.type == "function_item"
                    and any(
                        attr.startswith(
                            ("#[test]", "#[tokio::test", "#[actix_web::test")
                        )
                        for attr in attributes(node)
                    )
                }
            else:
                fixtures[file] = set()
        if test["symbol"] not in fixtures[file]:
            yield f"{test['path']}: {key}: default evidence must name an executable parser test"


def run(root):
    registry = load(root)
    diagnostics = list(governance_errors(registry))
    diagnostics.extend(compare(registry, evidence(root, registry)))
    diagnostics.extend(default_fixture_errors(root, registry))
    return registry, sorted(set(diagnostics))
