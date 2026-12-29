pub use authority_rules::{accepts_readonly_get_parameter_privilege, accepts_shared_resource, covers_required_action, one_authenticated_user, validate_evidence};

verus! {

pub open spec fn drain_evidence_rule(evidence: &str, result: crate::Result<()>) -> bool {
    let present = evidence.spec_bytes().len() <= 2048 && exists |i: int| 0 <= i < evidence@.len()
        && !(#[trigger] evidence@[i]).is_whitespace();
    result == if present { Ok(()) } else { Err("a bounded reviewed drain evidence reference is required") }
}

pub open spec fn shared_resource_rule(field_count: usize, database: Option<&str>, expected: &str, result: bool) -> bool {
    result == (database.is_some() && database->Some_0@ == expected@ && field_count == 2)
}

pub open spec fn one_authenticated_user_rule(count: usize, result: bool) -> bool {
    result == (count == 1)
}

pub open spec fn grant_covers(grant: (&str, &str), collection: &str, action: &str) -> bool {
    grant.1@ == action@ && (grant.0@ == collection@ || grant.0@.len() == 0)
}

pub open spec fn required_action_rule(grants: &[(&str, &str)], collection: &str, action: &str, result: bool) -> bool {
    result == (exists |i: int| 0 <= i < grants@.len() && grant_covers(#[trigger] grants@[i], collection, action))
}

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
