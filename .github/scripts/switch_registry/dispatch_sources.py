"""Bind catalog maps to typed source families and existing adapter boundaries."""

from collections import defaultdict

from .model import Site

AM = "api/crates/cma/src/config/"
EG = "api/crates/cmaeg/src/"
LOOKUP = "api/crates/cma-effective-config/src/lookup.rs"


def source_families(reads, registered):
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
        if read.key in registered and path in {
            AM + "effective.rs",
            AM + "effective/flags.rs",
            AM + "effective/scalars.rs",
            AM + "effective/protected.rs",
            AM + "diagnostic_settings.rs",
        } and read.surface in {"descriptor", "protected-descriptor", "rust-reference"}:
            families["am-descriptors"].add(read.key)
        if read.surface == "bundle" or (
            path == AM + "feature_switches.rs" and read.site.symbol == "BUNDLE"
        ):
            families["numbered"].add(read.key)
    return {
        Site(AM + "features/gates.rs", "flag"): families["am-flags"],
        Site(EG + "config/graduated.rs", "resolve"): families["eg-flags"],
        Site(LOOKUP, "native"): families["eg-descriptors"],
        Site(LOOKUP, "unicode"): families["eg-descriptors"] | families["am-descriptors"],
        Site(LOOKUP, "names_with_prefix"): families["numbered"],
        Site(AM + "feature_switches.rs", "env_names"): families["numbered"],
    }
