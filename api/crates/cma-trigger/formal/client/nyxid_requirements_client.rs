use cma_trigger::nyxid::requirements_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_nyxid_requirements_catalog(missing: bool, alias: bool) {
    let already_bound = nyxid_requirements_catalog_needed(false,true);
    assert(!already_bound); // checks nyxid_requirements_catalog_result with check_nyxid_requirements_catalog in launch_requirements_use_catalog_only_for_missing_aliases
    let missing_alias = nyxid_requirements_catalog_needed(true,true);
    assert(missing_alias);
    let unadvertised = nyxid_requirements_catalog_needed(missing,false);
    assert(!unadvertised);
    let needs_catalog = nyxid_requirements_catalog_needed(true,alias);
    assert(needs_catalog == alias);
}

pub fn check_nyxid_requirements_route(route: &str) {
    let shadowed = nyxid_requirements_route(false,Some("other-catalog"));
    assert(shadowed is None); // checks nyxid_requirements_route_result with check_nyxid_requirements_route in launch_requirements_probe_only_the_selected_usable_owner_row
    let fallback = nyxid_requirements_route(true,Some("exact-catalog"));
    assert(fallback is Some && fallback->0@ == "exact-catalog"@);
    let no_route = nyxid_requirements_route(true,None);
    assert(no_route is None);
    let canonical = nyxid_requirements_route(true,Some(route));
    assert(canonical is Some && canonical->0@ == route@);
}

pub fn check_nyxid_requirements_probe(id: &str, slug: &str, requested: &str, satisfied: bool) {
    assert("selected"@ != "api-github"@ && "owner-service"@ != "api-github"@) by(compute);
    let aliased = Some(NyxidRequirementBinding {
        id: "selected", slug: "owner-service", catalog_slug: Some("api-github"),
    });
    let probe = nyxid_requirements_probe("selected",true,aliased);
    assert(probe is Some && probe->0.github); // checks nyxid_requirements_probe_result with check_nyxid_requirements_probe in launch_requirements_preserve_exact_github_readiness_binding
    assert(probe->0.id@ == "selected"@ && probe->0.slug@ == "owner-service"@);
    let inactive = nyxid_requirements_probe("selected",false,aliased);
    assert(inactive is None);
    let denied = nyxid_requirements_probe(requested,satisfied,None);
    assert(denied is None);
    let plan = nyxid_requirements_probe(requested,satisfied,Some(NyxidRequirementBinding {
        id, slug, catalog_slug: None,
    }));
    assert((plan is Some) == satisfied);
    assert(plan is Some ==> plan->0.id@ == id@ && plan->0.slug@ == slug@);
}
}
