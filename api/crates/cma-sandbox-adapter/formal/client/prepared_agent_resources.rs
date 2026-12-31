use cma_sandbox_adapter::agent_resource_policy::{
    branch_suffix_offset, prepared_conversation_matches, prepared_stream_present,
    resource_base_matches, resource_branch_matches, resource_receipt_matches, valid_resource_commit,
    ExpectedResources, ObservedResources,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_branch_suffix_offset(name: &[u8], branch: &[u8]) {
    let observed = branch_suffix_offset(name, branch);
    let ghost exact = branch@.len() == name@.len() + 69
        && branch@[0] == 99 && branch@[1] == 109 && branch@[2] == 97 && branch@[3] == 47
        && branch@[name@.len() as int + 4] == 45
        && name@ =~= branch@.subrange(4, name@.len() as int + 4);
    assert((observed is Some) == exact && (observed is Some ==> observed->Some_0 == name@.len() + 5)); // checks branch_suffix_offset_rule with check_branch_suffix_offset in prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
}

spec fn commit_bytes(bytes: Seq<u8>) -> bool {
    (bytes.len() == 40 || bytes.len() == 64)
        && forall |i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes[i];
            48 <= byte <= 57 || 97 <= byte <= 102
        }
}

pub fn check_resource_commit(bytes: &[u8]) {
    let observed = valid_resource_commit(bytes);
    assert(observed == commit_bytes(bytes@)); // checks resource_commit_rule with check_resource_commit in prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
    assert(!observed || bytes@.len() == 40 || bytes@.len() == 64);
}

pub fn check_resource_base(expected: &str, observed: &str) {
    let accepted = resource_base_matches(expected, observed);
    assert(!accepted == (!commit_bytes(observed.spec_bytes()) || (commit_bytes(expected.spec_bytes()) && expected@ != observed@))); // checks resource_base_matches_rule with check_resource_base in prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
}

pub fn check_resource_branch(expected: Option<&str>, observed: Option<&str>) {
    let accepted = resource_branch_matches(expected, observed);
    assert(!accepted == (observed is None || (expected is Some && observed is Some && expected->Some_0@ != observed->Some_0@))); // checks resource_branch_matches_rule with check_resource_branch in prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
}

pub fn check_prepared_conversation(expected: &str, observed: &str) {
    let accepted = prepared_conversation_matches(expected, observed);
    let ghost text = observed@;
    let ghost good = 1 <= vstd::utf8::encode_utf8(text).len() <= 512
        && (text.len() > 0 ==> !text[0].is_whitespace() && !text[text.len() - 1].is_whitespace())
        && forall |i: int| 0 <= i < text.len() ==> {
            let code = (#[trigger] text[i]) as u32;
            32 <= code && (code < 127 || 160 <= code)
        };
    assert(!accepted == (expected@ != observed@ || !good)); // checks prepared_conversation_matches_rule with check_prepared_conversation in prepared_agent_resources::preparation_reports_the_first_receipt_refusal
}

pub fn check_prepared_stream(stream: u128) {
    let accepted = prepared_stream_present(stream);
    assert(!accepted == (stream == 0)); // checks prepared_stream_present_rule with check_prepared_stream in prepared_agent_resources::preparation_reports_the_first_receipt_refusal
    let first = prepared_stream_present(1);
    assert(first);
}

spec fn component(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 64 && bytes[0] != 46
        && forall |i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes[i];
            48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
                || byte == 45 || byte == 46 || byte == 95
        }
}

pub fn check_resource_receipt(expected: ExpectedResources<'_>, observed: ObservedResources<'_>) {
    let ghost captured = (expected, observed);
    let result = resource_receipt_matches(expected, observed);
    let ghost expected = captured.0;
    let ghost observed = captured.1;
    assert({ // checks resource_receipt_matches_rule with check_resource_receipt in prepared_agent_resources::resource_receipt_keeps_path_and_branch_identity
        !result == (
            !component(expected.agent.spec_bytes())
            || !component(expected.workspace.spec_bytes())
            || !component(expected.worktree.spec_bytes())
            || expected.agent@ != observed.agent@
            || !observed.worktree_path_matches
            || !observed.home_path_matches
            || observed.branch_operation is None
            || (expected.branch_operation is Some && observed.branch_operation is Some
                && expected.branch_operation->Some_0@ != observed.branch_operation->Some_0@)
            || !commit_bytes(observed.base.spec_bytes())
            || (commit_bytes(expected.base.spec_bytes()) && expected.base@ != observed.base@)
        )
    });
}

}
