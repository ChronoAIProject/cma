use cma_core_store::{
    agent_tool_open_identity::OpenSettlement, operation_rules::tool_open_helpers::*,
};
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;

verus! {

pub fn check_subject() {
    let record = &3u8;
    let qualifies = |value: &u8| -> (answer: bool) ensures answer == (*value == 3) { *value == 3 };
    assert(qualifies.ensures((record,), true));
    let qualified = tool_open_subject(Some(record), qualifies);
    assert(qualified == Some(record)); // checks tool_open_subject_rule with tool_open_helpers_client::check_subject in tool_open_helpers::open_subject_and_parents_require_the_original_records
    let refused = tool_open_subject(Some(&4u8), |value: &u8| -> (answer: bool) ensures answer == (*value == 3) { *value == 3 });
    assert(refused is None);
}

pub fn check_parents() {
    let agent = &3u8;
    let tree = &7u8;
    let paired = tool_open_parent_pair(Some(agent), Some(tree));
    assert(paired == Some((agent, tree))); // checks tool_open_parent_pair_rule with tool_open_helpers_client::check_parents in tool_open_helpers::open_subject_and_parents_require_the_original_records
    let missing = tool_open_parent_pair(Some(agent), None::<&u8>);
    assert(missing is None);
}

pub fn check_lineage() {
    let invalid = tool_open_lineage(Err(7u8));
    assert(!invalid); // checks tool_open_lineage_rule with tool_open_helpers_client::check_lineage in tool_open_helpers::legacy_decodes_and_lineage_refusals_keep_distinct_results
    let valid = tool_open_lineage(Ok::<(), u8>(()));
    assert(valid);
}

pub fn check_decoded() {
    let observed = tool_open_decoded(Ok::<u8, u8>(7));
    assert(observed == Some(7u8)); // checks tool_open_decoded_rule with tool_open_helpers_client::check_decoded in tool_open_helpers::legacy_decodes_and_lineage_refusals_keep_distinct_results
    let malformed = tool_open_decoded(Err::<u8, u8>(4));
    assert(malformed is None);
}

pub fn check_settled_entry() {
    let id = "conversation";
    let missing = tool_open_settled_entry(WorktreeStatus::Ready, None, None);
    assert(!missing); // checks tool_open_settled_entry_rule with tool_open_helpers_client::check_settled_entry in tool_open_helpers::settlement_needs_present_conversation_and_exact_writer
    let valid = tool_open_settled_entry(WorktreeStatus::Ready, Some(id), Some(id));
    assert(valid);
    let invalid = tool_open_settled_entry(WorktreeStatus::Creating, Some(id), Some(id));
    assert(!invalid);
}

pub fn check_fence() {
    let older = tool_open_witness_fence(7, Some(6));
    assert(!older); // checks tool_open_witness_fence_rule with tool_open_helpers_client::check_fence in tool_open_helpers::settlement_needs_present_conversation_and_exact_writer
    let exact = tool_open_witness_fence(7, Some(7));
    assert(exact);
}

pub fn check_route() {
    proof { reveal_strlit("restart_agent"); reveal_strlit("other"); }
    let missing = tool_open_settled_route(Some("restart_agent"), true, true, None::<&u8>);
    assert(missing is Refuse); // checks tool_open_settled_route_rule with tool_open_helpers_client::check_route in tool_open_helpers::settlement_routes_restart_and_legacy_startup_independently
    let read = tool_open_settled_route(Some("restart_agent"), true, true, Some(&7u8));
    assert(read matches SettledOpenRoute::Restart(record) && *record == 7);
    let startup = tool_open_settled_route(None, false, false, None::<&u8>);
    assert(startup is Startup);
    let malformed = tool_open_settled_route(None, false, true, Some(&7u8));
    assert(malformed is Refuse);
}

pub fn check_startup() {
    proof { reveal_strlit("operation"); reveal_strlit("foreign"); }
    let operation = "operation";
    let created = "created";
    let digest = "digest";
    let effect = "effect";
    let agent = "agent";
    let conversation = "conversation";
    let path = "path";
    let branch = "branch";
    let commit = "commit";
    let provenance = &4u8;
    let expected = OpenStartupExpected {
        operation, revision: 8, created_at: created, originating_fence: 5, write_fence: 7,
        request_digest: digest, effect_id: effect, agent, conversation: Some(conversation),
        generation: Some(2), path, branch, base_commit: commit, provenance,
    };
    let witness = OpenStartupWitness {
        settlement: Some(OpenSettlement { operation: Some(operation), fence: Some(7), generation: Some(8) }),
        originating_fence: Some(5), request_digest: Some(digest), created_at: Some(created),
        provenance: Some(provenance), agent, effect_id: effect, derived_effect: effect, proof_digest: digest,
        write_fence: 7, conversation, generation: 2, path, branch, base_commit: commit,
    };
    let wrong = OpenStartupWitness { base_commit: "foreign", ..witness };
    proof { reveal_strlit("commit"); }
    let refused = tool_open_startup_witness(&expected, &wrong,
        |left: &u8, right: &u8| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    assert(!refused); // checks tool_open_startup_witness_rule with tool_open_helpers_client::check_startup in tool_open_helpers::startup_witness_keeps_exact_receipt_and_all_original_coordinates
    let comparator = |left: &u8, right: &u8| -> (equal: bool)
        ensures equal == (*left == *right) { *left == *right };
    assert(comparator.ensures((provenance, provenance), true));
    assert(tool_open_provenance_equal(provenance, provenance, comparator));
    let accepted = tool_open_startup_witness(&expected, &witness, comparator);
    assert(accepted);
}

pub fn check_provenance() {
    let absent = tool_open_provenance(None, &7u8, |left: &u8, right: &u8|
        -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    assert(!absent); // checks tool_open_provenance_rule with tool_open_helpers_client::check_provenance in tool_open_helpers::restart_witness_requires_the_raw_provenance_and_exact_tag
    let record = &7u8;
    let same = |left: &u8, right: &u8| -> (equal: bool)
        ensures equal == (*left == *right) { *left == *right };
    assert(same.ensures((record, record), true));
    assert(tool_open_provenance_equal(record, record, same));
    let exact = tool_open_provenance(Some(record), record, same);
    assert(exact);
}

pub fn check_restart_dispatch() {
    let effect = "effect";
    let digest = "digest";
    let expected = OpenRestartDispatch { fence: 7, effect, digest };
    let earlier = OpenRestartDispatch { fence: 6, effect, digest };
    let refused = tool_open_restart_dispatch(WorktreeStatus::Ready, expected, earlier, effect);
    assert(!refused); // checks tool_open_restart_dispatch_rule with tool_open_helpers_client::check_restart_dispatch in tool_open_helpers::restart_dispatch_and_attachment_preserve_exact_identity
    let accepted = tool_open_restart_dispatch(WorktreeStatus::Ready,
        OpenRestartDispatch { fence: 7, effect, digest }, OpenRestartDispatch { fence: 7, effect, digest }, effect);
    assert(accepted);
}

pub fn check_restart_attachment() {
    let digest = "digest";
    let agent = "agent";
    let id = "id";
    let effect = "effect";
    let stored = OpenRestartAttachment {
        digest, agent, conversation: Some(id), live_conversation: Some(id), operation: effect, resume: None,
    };
    let refused = tool_open_restart_attachment(digest, agent, Some(id), effect, stored);
    assert(!refused); // checks tool_open_restart_attachment_rule with tool_open_helpers_client::check_restart_attachment in tool_open_helpers::restart_dispatch_and_attachment_preserve_exact_identity
    let exact = tool_open_restart_attachment(digest, agent, Some(id), effect, OpenRestartAttachment {
        digest, agent, conversation: Some(id), live_conversation: Some(id), operation: effect, resume: Some(id),
    });
    assert(exact);
}

pub fn check_optional_text() {
    let value = "present";
    let absent = tool_open_optional_text(None, Some(value));
    assert(!absent); // checks tool_open_optional_text_rule with tool_open_helpers_client::check_optional_text in tool_open_helpers::restart_dispatch_and_attachment_preserve_exact_identity
    let both_absent = tool_open_optional_text(None, None);
    assert(both_absent);
    let exact = tool_open_optional_text(Some(value), Some(value));
    assert(exact);
}

pub fn check_restart_tag() {
    proof { reveal_strlit("restart"); reveal_strlit("startup"); }
    let changed = tool_open_restart_witness_tag(Some("startup"));
    assert(!changed); // checks tool_open_restart_witness_tag_rule with tool_open_helpers_client::check_restart_tag in tool_open_helpers::restart_witness_requires_the_raw_provenance_and_exact_tag
    let exact = tool_open_restart_witness_tag(Some("restart"));
    assert(exact);
}

proof fn tool_open_subject_has_one_answer<'a, A, F: FnOnce(&'a A) -> bool>(
    observed: Option<&'a A>, qualify: F, one: Option<&'a A>, other: Option<&'a A>,
)
    requires
        observed matches Some(record) ==> tool_open_subject_answer(record, qualify),
        tool_open_subject_rule(observed, qualify, one),
        tool_open_subject_rule(observed, qualify, other),
    ensures one == other,
{}

proof fn tool_open_provenance_has_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: Option<&'a P>, expected: &'a P, same: F, one: bool, other: bool,
)
    requires
        observed matches Some(stored) ==> tool_open_provenance_answer(stored, expected, same),
        tool_open_provenance_rule(observed, expected, same, one),
        tool_open_provenance_rule(observed, expected, same, other),
    ensures one == other,
{}

proof fn tool_open_startup_witness_has_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    expected: &OpenStartupExpected<'a, P>, witness: &OpenStartupWitness<'a, P>, same: F,
    one: bool, other: bool,
)
    requires
        witness.provenance matches Some(stored) ==> tool_open_provenance_answer(stored, expected.provenance, same),
        tool_open_startup_witness_rule(expected, witness, same, one),
        tool_open_startup_witness_rule(expected, witness, same, other),
    ensures one == other,
{}

}
