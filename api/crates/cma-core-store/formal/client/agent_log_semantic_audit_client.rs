use cma_core_store::agent_log_storage::semantic_audit::rules::{
    audit_row, audit_step, same_position, AuditRow, AuditStep, AuditedAgent, PriorCheckpoint,
};
use vstd::prelude::*;

verus! {

pub fn audit_requires_the_original_revision_and_head(current: (u64, u64), other: (u64, u64)) {
    let candidate = same_position(other, current);
    let current_position = same_position((5, 7), (5, 7));
    let old_revision = same_position((4, 7), (5, 7));
    let old_head = same_position((5, 6), (5, 7));
    assert(candidate == (other.0 == current.0 && other.1 == current.1) && current_position && !old_revision && !old_head); // checks audit_checkpoint_position with agent_log_semantic_audit_client::audit_requires_the_original_revision_and_head in agent_log_strand_c::agent_log_semantic_audit::semantic_audit_revokes_only_the_matching_checkpoint
}

pub fn only_an_invalid_fold_without_a_row_is_looked_up(row: &u64) {
    let reused = audit_row(true, Some(row));
    let observed = audit_row(false, Some(row));
    let missing = audit_row::<u64>(false, None);
    let ghost exact = reused is Unneeded && observed == AuditRow::Observed(row) && missing is LookUp;
    assert(exact); // checks audit_row_selection with agent_log_semantic_audit_client::only_an_invalid_fold_without_a_row_is_looked_up in agent_log_strand_c::agent_log_semantic_audit::semantic_audit_revokes_only_the_matching_checkpoint
}

pub fn only_a_trusted_prior_can_be_revoked(history: &[u8], other: &[u8])
    requires history@ != other@,
{
    let current = AuditedAgent { position: (5, 7), history };
    let matching_checkpoint = PriorCheckpoint { position: (5, 7), history, valid: true, matches_agent: true };
    let invalid = PriorCheckpoint { position: (5, 7), history, valid: false, matches_agent: true };
    let mismatched = PriorCheckpoint { position: (5, 7), history, valid: true, matches_agent: false };
    let foreign = PriorCheckpoint { position: (5, 7), history: other, valid: true, matches_agent: true };
    let older = PriorCheckpoint { position: (4, 7), history, valid: true, matches_agent: true };
    let first = audit_step(false, Some(matching_checkpoint), current, None);
    let refused = audit_step(false, Some(matching_checkpoint), current, Some(false));
    let confirmed = audit_step(false, Some(matching_checkpoint), current, Some(true));
    let reused = audit_step(true, Some(matching_checkpoint), current, Some(false));
    let untracked = audit_step(false, None, current, Some(false));
    let distrusted = audit_step(false, Some(invalid), current, Some(false));
    let disagreeing = audit_step(false, Some(mismatched), current, Some(false));
    let unrelated = audit_step(false, Some(foreign), current, Some(false));
    let outdated = audit_step(false, Some(older), current, Some(false));
    let ghost exact = first is Validate && refused is Quarantine && confirmed is Keep && reused is Keep
        && untracked is Keep && distrusted is Keep && disagreeing is Keep && unrelated is Keep && outdated is Keep;
    assert(exact); // checks audit_checkpoint_step with agent_log_semantic_audit_client::only_a_trusted_prior_can_be_revoked in agent_log_strand_c::agent_log_semantic_audit::semantic_audit_revokes_only_the_matching_checkpoint
}

}
