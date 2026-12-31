use super::exchange_policy::exchange_path_rule;
use cma_runtime_wire::provider_finality::provider_finality_identifier_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn branch_prefix(name: Seq<u8>, branch: Seq<u8>) -> bool {
    &&& branch.len() == name.len() + 69
    &&& branch[0] == b'c'
    &&& branch[1] == b'm'
    &&& branch[2] == b'a'
    &&& branch[3] == b'/'
    &&& branch[4 + name.len() as int] == b'-'
}

pub open spec fn branch_suffix_offset_rule(
    name: Seq<u8>, branch: Seq<u8>, result: Option<usize>,
) -> bool {
    let matches = branch_prefix(name, branch)
        && forall |i: int| 0 <= i < name.len() ==> (#[trigger] name[i]) == branch[4 + i];
    match result {
        Some(start) => matches && start == 5 + name.len(),
        None => !matches,
    }
}

pub open spec fn resource_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn resource_commit_rule(value: Seq<u8>) -> bool {
    (value.len() == 40 || value.len() == 64)
        && forall |i: int| 0 <= i < value.len() ==> resource_hex_byte(#[trigger] value[i])
}

pub open spec fn resource_base_matches_rule(expected: &str, observed: &str) -> bool {
    resource_commit_rule(observed.spec_bytes())
        && (!resource_commit_rule(expected.spec_bytes()) || expected@ == observed@)
}

pub open spec fn resource_branch_matches_rule(expected: Option<&str>, observed: Option<&str>) -> bool {
    match observed {
        None => false,
        Some(observed) => match expected {
            None => true,
            Some(expected) => expected@ == observed@,
        },
    }
}

pub open spec fn prepared_conversation_matches_rule(expected: &str, observed: &str) -> bool {
    expected@ == observed@ && provider_finality_identifier_rule(observed@)
}

pub open spec fn prepared_stream_present_rule(stream: u128) -> bool {
    stream > 0
}

pub open spec fn resource_receipt_matches_rule(
    expected: ExpectedResources, observed: ObservedResources,
) -> bool {
    &&& exchange_path_rule(expected.agent.spec_bytes(), true)
    &&& exchange_path_rule(expected.workspace.spec_bytes(), true)
    &&& exchange_path_rule(expected.worktree.spec_bytes(), true)
    &&& expected.agent@ == observed.agent@
    &&& observed.worktree_path_matches
    &&& observed.home_path_matches
    &&& resource_branch_matches_rule(expected.branch_operation, observed.branch_operation)
    &&& resource_base_matches_rule(expected.base, observed.base)
}

}
