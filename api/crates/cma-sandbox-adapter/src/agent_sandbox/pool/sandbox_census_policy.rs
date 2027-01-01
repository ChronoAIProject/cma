#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_census_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures census_bypasses_annotation_rule(owned, exact_home_name, result)))]
pub fn census_bypasses_annotation(owned: bool, exact_home_name: bool) -> bool {
    owned || exact_home_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures census_orphaned_owner_rule(api_version, kind, live, result)))]
pub fn census_orphaned_owner(api_version: &str, kind: &str, live: bool) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agents.x-k8s.io/v1beta1");
        reveal_strlit("Sandbox");
    }
    api_version == "agents.x-k8s.io/v1beta1" && kind == "Sandbox" && !live
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures census_annotation_outcome_rule(direct_valid, origin_scoped, result)))]
pub fn census_annotation_outcome(
    direct_valid: Option<bool>,
    origin_scoped: bool,
) -> Result<bool, ()> {
    if origin_scoped {
        Ok(true)
    } else if matches!(direct_valid, Some(false)) {
        Err(())
    } else {
        Ok(false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures census_direct_id_matches_rule(direct_valid, in_scope, result)))]
pub fn census_direct_id_matches(direct_valid: Option<bool>, in_scope: bool) -> bool {
    matches!(direct_valid, Some(true)) && in_scope
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures census_any_reference_rule(observed@, result)))]
pub fn census_any_reference(observed: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), !census_reference_prefix(observed@, index as int),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        if observed[index] {
            return true;
        }
        index += 1;
    }
    false
}
