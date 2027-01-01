use cma_core_store::agent_log_reader_rules::PreparedActiveProof;
use cma_core_store::agent_log_segments::active_proof::prepare::rules::{
    preceding_ordinal, prepared_leaves, prepared_tail_row, TailEntry, TailOwner,
};
use vstd::prelude::*;

verus! {

fn prepared_certificate_uses_the_exact_original_leaf_stream() {
    let scanned = [7u8, 8u8];
    let other = [7u8, 9u8];
    let missing = prepared_leaves(None, &scanned);
    let exact = prepared_leaves(Some((true, &scanned)), &scanned);
    let wrong_bytes = prepared_leaves(Some((true, &other)), &scanned);
    let wrong_tag = prepared_leaves(Some((false, &scanned)), &scanned);
    assert(missing is Publish && exact is Retain && wrong_bytes is Conflict && wrong_tag is Conflict); // checks active_certificate_prepared_leaves_rule with prepared_certificate_uses_the_exact_original_leaf_stream in active_certificate_prepare::prepared_certificate_uses_the_exact_original_leaf_stream
}

fn current_certificate_uses_only_the_immediate_positive_predecessor() {
    let negative = preceding_ordinal(-1);
    let first = preceding_ordinal(0);
    let successor = preceding_ordinal(1);
    let upper = preceding_ordinal(i64::MAX);
    assert(negative is None && first is None && successor == Some(0i64) && upper == Some(9_223_372_036_854_775_806i64)); // checks active_certificate_preceding_ordinal_rule with current_certificate_uses_only_the_immediate_positive_predecessor in active_certificate_prepare::current_state_checks_projection_before_the_exact_preceding_seal
}

fn tail_row_requires_exact_owner_position_and_creation_lineage() {
    let owner = TailOwner { agent: "agent", workspace: "workspace", worktree: "worktree", last: 2 };
    let first = prepared_tail_row(owner, 1, TailEntry {
        agent: "agent", sequence: 1, creation: Some(("workspace", "worktree")),
    });
    let next = prepared_tail_row(owner, 2, TailEntry {
        agent: "agent", sequence: 2, creation: None,
    });
    let foreign = prepared_tail_row(owner, 2, TailEntry {
        agent: "other", sequence: 2, creation: None,
    });
    let wrong_creation = prepared_tail_row(owner, 1, TailEntry {
        agent: "agent", sequence: 1, creation: Some(("other", "worktree")),
    });
    let missing_creation = prepared_tail_row(owner, 1, TailEntry {
        agent: "agent", sequence: 1, creation: None,
    });
    let extra = prepared_tail_row(owner, 3, TailEntry {
        agent: "agent", sequence: 3, creation: None,
    });
    let signed_limit = TailOwner { last: i64::MAX, ..owner };
    let outside_signed_width = prepared_tail_row(signed_limit, i64::MIN, TailEntry {
        agent: "agent", sequence: 9_223_372_036_854_775_808u64, creation: None,
    });
    assert(first && next && !foreign && !wrong_creation && !missing_creation && !extra && !outside_signed_width); // checks active_certificate_tail_row_rule with tail_row_requires_exact_owner_position_and_creation_lineage in active_certificate_prepare::tail_scan_checks_every_original_bson_row_and_completion
}

}
