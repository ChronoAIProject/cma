pub use authority_rules::accepts_readonly_get_parameter_privilege;

verus! {

pub open spec fn readonly_get_parameter_rule(
    grant_len: int,
    resource_len: int,
    is_cluster_grant: bool,
    actions_len: int,
    action_is_get_parameter: bool,
    result: bool,
) -> bool {
    result == (grant_len == 2 && resource_len == 1 && is_cluster_grant && actions_len == 1
        && action_is_get_parameter)
}

}
