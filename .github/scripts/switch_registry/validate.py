"""Join catalog claims with independently observed source evidence."""

from collections import defaultdict

from ci_tracks.syntax import RUST, descendants, parse
from effective_config_scope import attributes

from . import scan_rust, scan_web, scan_workflows
from .dispatch import authority
from .dispatch_baseline import LEGACY_SCOPE_DIGEST
from .dispatch_sources import source_families
from .model import SWITCH, Site
from .schema import load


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
    families = source_families((read for scan in scans for read in scan.reads), entries)
    for scan in scans:
        for failure in scan.unresolved:
            identifier = failure.site, failure.fingerprint
            mapping = mappings.get(identifier)
            if mapping is None:
                diagnostics.append(
                    f"{failure.site.path}:{failure.line}: unresolved switch lookup in {failure.site.symbol}"
                )
            else:
                used_mappings.add(identifier)
                if (
                    mapping["evidence"] == "legacy_unproven"
                    and scan.legacy_scope_digest != LEGACY_SCOPE_DIGEST
                ):
                    diagnostics.append(
                        "legacy callback source scope changed; review mapped inputs and workspace membership"
                    )
                elif not authority(failure, mapping, families):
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
    diagnostics = compare(registry, evidence(root, registry))
    diagnostics.extend(default_fixture_errors(root, registry))
    return registry, sorted(set(diagnostics))
