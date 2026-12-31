use cma_runtime_wire::provider_finality::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_resource_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures branch_suffix_offset_rule(name@, branch@, result)))]
pub fn branch_suffix_offset(name: &[u8], branch: &[u8]) -> Option<usize> {
    // "cma/" + the exact worktree name + "-" + a 64-byte digest.
    if branch.len() < 69
        || branch.len() - 69 != name.len()
        || branch[0] != b'c'
        || branch[1] != b'm'
        || branch[2] != b'a'
        || branch[3] != b'/'
        || branch[4 + name.len()] != b'-'
    {
        return None;
    }
    let mut matched = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            branch.len() == name.len() + 69,
            branch_prefix(name@, branch@),
            matched <= name.len(),
            forall |i: int| 0 <= i < matched ==> (#[trigger] name@[i]) == branch@[4 + i],
        decreases name.len() - matched
    ))]
    while matched < name.len() {
        if name[matched] != branch[4 + matched] {
            return None;
        }
        matched += 1;
    }
    Some(5 + name.len())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_commit_rule(value@)))]
pub fn valid_resource_commit(value: &[u8]) -> bool {
    if !matches!(value.len(), 40 | 64) {
        return false;
    }
    value.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == resource_hex_byte(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_base_matches_rule(expected, observed)))]
pub fn resource_base_matches(expected: &str, observed: &str) -> bool {
    valid_resource_commit(observed.as_bytes())
        && (!valid_resource_commit(expected.as_bytes()) || observed == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_branch_matches_rule(expected, observed)))]
pub fn resource_branch_matches(expected: Option<&str>, observed: Option<&str>) -> bool {
    match (expected, observed) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(expected), Some(observed)) => expected == observed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == prepared_conversation_matches_rule(expected, observed)))]
pub fn prepared_conversation_matches(expected: &str, observed: &str) -> bool {
    expected == observed && identifier(observed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == prepared_stream_present_rule(stream)))]
pub fn prepared_stream_present(stream: u128) -> bool {
    stream != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedResources<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub branch_operation: Option<&'a str>,
    pub base: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedResources<'a> {
    pub agent: &'a str,
    pub worktree_path_matches: bool,
    pub home_path_matches: bool,
    pub branch_operation: Option<&'a str>,
    pub base: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_receipt_matches_rule(expected, observed)))]
pub fn resource_receipt_matches(expected: ExpectedResources<'_>, observed: ObservedResources<'_>) -> bool {
    super::exchange_policy::path_component(expected.agent.as_bytes())
        && super::exchange_policy::path_component(expected.workspace.as_bytes())
        && super::exchange_policy::path_component(expected.worktree.as_bytes())
        && expected.agent == observed.agent
        && observed.worktree_path_matches
        && observed.home_path_matches
        && resource_branch_matches(expected.branch_operation, observed.branch_operation)
        && resource_base_matches(expected.base, observed.base)
}
