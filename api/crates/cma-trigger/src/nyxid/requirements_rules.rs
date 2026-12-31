//! Routing and credential-probe rules for NyxID Launch requirements.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("requirements_rules_spec.rs");

// Rule — Read the catalog when a requested service has neither an exact ID nor
// a slug binding in the owner listing and the listing advertises its catalog alias.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requirements_catalog_result(missing,alias,result)))]
pub fn nyxid_requirements_catalog_needed(missing: bool, alias: bool) -> bool {
    missing && alias
}

// Rule — A catalog route is eligible only for a missing direct binding.
// An ambiguous or unusable direct binding cannot be replaced with a catalog row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requirements_route_result(missing,route,result)))]
pub fn nyxid_requirements_route(missing: bool, route: Option<&str>) -> Option<&str> {
    if missing {
        route
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NyxidRequirementBinding<'a> {
    pub id: &'a str,
    pub slug: &'a str,
    pub catalog_slug: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NyxidRequirementProbe<'a> {
    pub id: &'a str,
    pub slug: &'a str,
    pub github: bool,
}

// Rule — Only a selected, satisfied owner row is probed. Use that exact ID
// and slug. Ask for readiness when the request, row slug or catalog alias
// identifies the GitHub capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requirements_probe_result(requested,satisfied,binding,result)))]
pub fn nyxid_requirements_probe<'a>(
    requested: &str,
    satisfied: bool,
    binding: Option<NyxidRequirementBinding<'a>>,
) -> Option<NyxidRequirementProbe<'a>> {
    match binding {
        Some(row) if satisfied => Some(NyxidRequirementProbe {
            id: row.id,
            slug: row.slug,
            github: row.slug == "api-github"
                || requested == "api-github"
                || row.catalog_slug == Some("api-github"),
        }),
        _ => None,
    }
}
