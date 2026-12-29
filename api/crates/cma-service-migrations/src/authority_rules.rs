#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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
