#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::drain_evidence_rule(evidence, result)))]
pub fn validate_evidence(evidence: &str) -> crate::Result<()> {
    let bytes = evidence.as_bytes();
    if bytes.len() <= 2048
        && evidence.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
            |scalar| !scalar.is_whitespace(),
        )
    {
        Ok(())
    } else {
        Err("a bounded reviewed drain evidence reference is required")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::shared_resource_rule(field_count, database, expected, result)))]
pub fn accepts_shared_resource(field_count: usize, database: Option<&str>, expected: &str) -> bool {
    field_count == 2 && matches!(database, Some(actual) if actual == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::one_authenticated_user_rule(count, result)))]
pub fn one_authenticated_user(count: usize) -> bool {
    count == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::required_action_rule(grants, collection, action, result)))]
pub fn covers_required_action(grants: &[(&str, &str)], collection: &str, action: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= grants.len(),
            forall |i: int| 0 <= i < index ==> !super::grant_covers(#[trigger] grants@[i], collection, action),
        decreases grants.len() - index
    ))]
    while index < grants.len() {
        let (name, granted) = grants[index];
        if (name == collection || name.is_empty()) && granted == action {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::readonly_get_parameter_rule(grant_len as int, resource_len as int, is_cluster_grant, actions_len as int, action_is_get_parameter, result)))]
pub fn accepts_readonly_get_parameter_privilege(
    grant_len: usize,
    resource_len: usize,
    is_cluster_grant: bool,
    actions_len: usize,
    action_is_get_parameter: bool,
) -> bool {
    grant_len == 2
        && resource_len == 1
        && is_cluster_grant
        && actions_len == 1
        && action_is_get_parameter
}
