"""Bind catalog maps to typed source families and existing adapter boundaries."""

from collections import defaultdict

from .model import Site

AM = "api/crates/cma-agent-manager/src/config/"
EG = "api/crates/cmaeg/src/"
LOOKUP = "api/crates/cma-effective-config/src/lookup.rs"


def source_families(reads):
    """Source-defined membership for adapters with typed or declared input domains."""
    families = defaultdict(set)
    for read in reads:
        if read.test:
            continue
        path = read.site.path
        if read.surface == "am-flag":
            families["am-flags"].add(read.key)
        if read.surface in {"descriptor", "protected-descriptor"} and path.startswith(
            EG
        ):
            families["eg-descriptors"].add(read.key)
            if path == EG + "effective_config/flags.rs":
                families["eg-flags"].add(read.key)
        if read.surface == "bundle" or (
            path == AM + "feature_switches.rs" and read.site.symbol == "BUNDLE"
        ):
            families["numbered"].add(read.key)
    return {
        Site(AM + "features/gates.rs", "flag"): families["am-flags"],
        Site(EG + "config/graduated.rs", "resolve"): families["eg-flags"],
        Site(LOOKUP, "native"): families["eg-descriptors"],
        Site(LOOKUP, "unicode"): families["eg-descriptors"],
        Site(AM + "feature_switches.rs", "env_names"): families["numbered"],
    }
