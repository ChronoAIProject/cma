use cma_core_store::agent_log_segments::audit::progress_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn stored_positions_keep_their_width() {
    let (record, checkpoint) = progress_integer_fields();
    let ghost exact = record@[0]@ == "format_version"@ && record@[1]@ == "expires_at_ms"@ && record@[2]@ == "fence"@
        && record@[3]@ == "step"@ && record@[4]@ == "through_seq"@ && record@[5]@ == "head_revision"@
        && checkpoint@[0]@ == "next_ordinal"@ && checkpoint@[1]@ == "checked_entries"@ && checkpoint@[2]@ == "checked_bytes"@;
    assert(exact); // checks agent_log_audit_integer_fields_rule with agent_log_audit_progress_client::stored_positions_keep_their_width in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn only_stored_spellings_name_a_status(other: &str)
    requires other@ != "running"@, other@ != "complete"@, other@ != "installed"@, other@ != "cancelled"@, other@ != "corrupt"@,
{
    let running = audit_status("running");
    let complete = audit_status("complete");
    let corrupt = audit_status("corrupt");
    let unknown = audit_status(other);
    proof { reveal_strlit("running"); reveal_strlit("complete"); reveal_strlit("installed"); reveal_strlit("cancelled"); reveal_strlit("corrupt"); }
    let ghost exact = running == Some(AuditStatus::Running) && complete == Some(AuditStatus::Complete)
        && corrupt == Some(AuditStatus::Corrupt) && unknown is None;
    assert("complete"@.len() == 8 && "running"@.len() == 7 && "corrupt"@.len() == 7 && "installed"@.len() == 9 && "cancelled"@.len() == 9);
    assert("corrupt"@[0] != "running"@[0]);
    assert(exact); // checks agent_log_audit_status_rule with agent_log_audit_progress_client::only_stored_spellings_name_a_status in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_request_names_a_bounded_agent_and_audit(agent: &str, audit: &str, wide: &str)
    requires 1 <= agent.spec_bytes().len() <= 128, 1 <= audit.spec_bytes().len() <= 128, wide.spec_bytes().len() == 129,
{
    let admitted = audit_request(agent, audit);
    let agent_bound = audit_request(wide, audit);
    let audit_bound = audit_request(agent, wide);
    assert(admitted && agent_bound && !audit_bound); // checks agent_log_audit_request_rule with agent_log_audit_progress_client::a_request_names_a_bounded_agent_and_audit in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_new_holder_takes_the_next_fence() {
    let stored = StoredClaim { status: AuditStatus::Running, expires: 10, fence: 4, collecting: false };
    let partial = StoredClaim { status: AuditStatus::Running, expires: 10, fence: 4, collecting: true };
    let done = StoredClaim { status: AuditStatus::Complete, expires: 0, fence: 4, collecting: false };
    let resumed = claim_step(stored, false, 10);
    let abandoned = claim_step(partial, false, 10);
    let held = claim_step(stored, false, 9);
    let cancelled = claim_step(stored, true, 9);
    let settled = claim_step(done, true, 9);
    let ghost exact = resumed == ClaimStep::Write(ClaimWrite { fence: 5, expires: 30_010, keep_stage: true, expired_by: Some(10) })
        && abandoned == ClaimStep::Write(ClaimWrite { fence: 5, expires: 30_010, keep_stage: false, expired_by: Some(10) })
        && cancelled == ClaimStep::Write(ClaimWrite { fence: 5, expires: 0, keep_stage: false, expired_by: None })
        && held is Held && settled is Settled;
    assert(exact); // checks agent_log_audit_claim_rule with agent_log_audit_progress_client::a_new_holder_takes_the_next_fence in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn every_write_takes_the_next_step() {
    let running = write_lease(true, 6, 100);
    let released = write_lease(false, 6, 100);
    let exhausted = write_lease(false, i64::MAX, 100);
    let ghost exact = running == Some(WriteLease { step: 7, expires: 30_100 })
        && released == Some(WriteLease { step: 7, expires: 0 }) && exhausted is None;
    assert(exact); // checks agent_log_audit_lease_rule with agent_log_audit_progress_client::every_write_takes_the_next_step in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

fn stored<'a>(id: &'a str, agent: &'a str, audit: &'a str, name: &'a str, result: &'a str, status: AuditStatus, staged: bool, revision: i64) -> (value: StoredProgress<'a>)
    ensures value == (StoredProgress {
        identity: ProgressIdentity { id, agent, audit, incarnation: name }, format: 2, status: Some(status), staged,
        through: 9, revision, fence: 1, step: 2, generation: result }),
{
    StoredProgress {
        identity: ProgressIdentity { id, agent, audit, incarnation: name }, format: 2, status: Some(status), staged,
        through: 9, revision, fence: 1, step: 2, generation: result,
    }
}

fn captured<'a>(agent: &'a str, name: &'a str, live: &'a str) -> (value: CapturedLog<'a>)
    ensures value == (CapturedLog {
        agent, agent_last: 9, head_agent: agent, incarnation: name, last: 9, revision: 3, ordinal: 1, lifetime: 90, generation: live }),
{
    CapturedLog { agent, agent_last: 9, head_agent: agent, incarnation: name, last: 9, revision: 3, ordinal: 1, lifetime: 90, generation: live }
}

pub fn progress_resumes_only_with_every_copied_coordinate(
    id: &str, agent: &str, audit: &str, name: &str, other: &str, result: &str, live: &str,
)
    requires name@ != other@, result@ != live@, 1 <= result.spec_bytes().len() <= 160,
{
    let prefix = StoredCheckpoint { next_ordinal: 1, entries: 5, bytes: 50, semantic: 5 };
    let ahead = StoredCheckpoint { next_ordinal: 1, entries: 5, bytes: 50, semantic: 6 };
    let exact = progress_admitted(stored(id, agent, audit, name, result, AuditStatus::Running, true, 3),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), prefix);
    let foreign = progress_admitted(stored(id, agent, audit, other, result, AuditStatus::Running, true, 3),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), prefix);
    let stale = progress_admitted(stored(id, agent, audit, name, result, AuditStatus::Running, true, 2),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), prefix);
    let staged = progress_admitted(stored(id, agent, audit, name, result, AuditStatus::Complete, true, 3),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), prefix);
    let shared = progress_admitted(stored(id, agent, audit, name, live, AuditStatus::Running, true, 3),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), prefix);
    let split = progress_admitted(stored(id, agent, audit, name, result, AuditStatus::Running, true, 3),
        ProgressIdentity { id, agent, audit, incarnation: name }, captured(agent, name, live), ahead);
    assert(exact && !foreign && !stale && !staged && !shared && !split); // checks agent_log_audit_progress_rule with agent_log_audit_progress_client::progress_resumes_only_with_every_copied_coordinate in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_stage_keeps_its_own_generation(stage: &str, result: &str, live: &str)
    requires stage@ != result@, stage@ != live@, 1 <= stage.spec_bytes().len() <= 160,
{
    let private = stage_private(stage, result, live);
    let published = stage_private(stage, result, stage);
    let promoted = stage_private(stage, stage, live);
    assert(private && !published && !promoted); // checks agent_log_audit_stage_rule with agent_log_audit_progress_client::a_stage_keeps_its_own_generation in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_promoting_unit_is_exactly_the_next_one(agent: &str, name: &str, live: &str) {
    let prefix = StoredCheckpoint { next_ordinal: 1, entries: 5, bytes: 50, semantic: 5 };
    let next = StoredCheckpoint { next_ordinal: 2, entries: 9, bytes: 90, semantic: 9 };
    let skipped = StoredCheckpoint { next_ordinal: 3, entries: 9, bytes: 90, semantic: 9 };
    let exact = promotion_admitted(PromotingUnit { completed: next, tail: true, cursor: None }, prefix, captured(agent, name, live), (4, 40));
    let hidden = promotion_admitted(PromotingUnit { completed: next, tail: false, cursor: None }, prefix, captured(agent, name, live), (4, 40));
    let jumped = promotion_admitted(PromotingUnit { completed: skipped, tail: true, cursor: None }, prefix, captured(agent, name, live), (4, 40));
    let rows = promotion_admitted(PromotingUnit { completed: next, tail: true, cursor: None }, prefix, captured(agent, name, live), (3, 40));
    let bytes = promotion_admitted(PromotingUnit { completed: next, tail: true, cursor: None }, prefix, captured(agent, name, live), (4, 39));
    assert(exact && !hidden && !jumped && !rows && !bytes); // checks agent_log_audit_promotion_rule with agent_log_audit_progress_client::a_promoting_unit_is_exactly_the_next_one in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn only_a_promoting_stage_has_a_checkpoint(phase: &str, other: &str)
    requires phase@ == "promoting"@, other@ != "promoting"@,
{
    let promoting = stage_checkpointed(Some(phase));
    let collecting = stage_checkpointed(Some(other));
    let absent = stage_checkpointed(None);
    assert(promoting && !collecting && !absent); // checks agent_log_audit_stage_phase_rule with agent_log_audit_progress_client::only_a_promoting_stage_has_a_checkpoint in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_stage_is_private_and_the_next_unit(stage: &str, result: &str, agent: &str, name: &str, live: &str)
    requires stage@ != result@, stage@ != live@, 1 <= stage.spec_bytes().len() <= 160,
{
    let prefix = StoredCheckpoint { next_ordinal: 1, entries: 5, bytes: 50, semantic: 5 };
    let next = StoredCheckpoint { next_ordinal: 2, entries: 9, bytes: 90, semantic: 9 };
    let skipped = StoredCheckpoint { next_ordinal: 3, entries: 9, bytes: 90, semantic: 9 };
    let collecting = stage_admitted(stage, result, None, prefix, captured(agent, name, live), (4, 40));
    let shared = stage_admitted(live, result, None, prefix, captured(agent, name, live), (4, 40));
    let exact = stage_admitted(stage, result, Some(PromotingUnit { completed: next, tail: true, cursor: None }), prefix, captured(agent, name, live), (4, 40));
    let published = stage_admitted(live, result, Some(PromotingUnit { completed: next, tail: true, cursor: None }), prefix, captured(agent, name, live), (4, 40));
    let jumped = stage_admitted(stage, result, Some(PromotingUnit { completed: skipped, tail: true, cursor: None }), prefix, captured(agent, name, live), (4, 40));
    assert(collecting && !shared && exact && !published && !jumped); // checks agent_log_audit_stage_admission_rule with agent_log_audit_progress_client::a_stage_is_private_and_the_next_unit in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_checkpoint_ends_inside_the_captured_log(agent: &str, name: &str, live: &str) {
    let log = captured(agent, name, live);
    let exact = checkpoint_within(StoredCheckpoint { next_ordinal: 2, entries: 9, bytes: 90, semantic: 9 }, &log);
    let later = checkpoint_within(StoredCheckpoint { next_ordinal: 3, entries: 9, bytes: 90, semantic: 9 }, &log);
    let longer = checkpoint_within(StoredCheckpoint { next_ordinal: 2, entries: 10, bytes: 90, semantic: 10 }, &log);
    let larger = checkpoint_within(StoredCheckpoint { next_ordinal: 2, entries: 9, bytes: 91, semantic: 9 }, &log);
    let ahead = checkpoint_within(StoredCheckpoint { next_ordinal: 2, entries: 8, bytes: 90, semantic: 9 }, &log);
    let negative = checkpoint_within(StoredCheckpoint { next_ordinal: -1, entries: 8, bytes: 90, semantic: 8 }, &log);
    assert(exact && !later && !longer && !larger && !ahead && !negative); // checks audit_checkpoint_within with agent_log_audit_progress_client::a_checkpoint_ends_inside_the_captured_log in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

pub fn a_generation_has_one_to_160_bytes(empty: &str, short: &str, full: &str, long: &str)
    requires empty.spec_bytes().len() == 0, short.spec_bytes().len() == 1, full.spec_bytes().len() == 160, long.spec_bytes().len() == 161,
{
    let none = generation_bounded(empty);
    let one = generation_bounded(short);
    let most = generation_bounded(full);
    let over = generation_bounded(long);
    assert(!none && one && most && !over); // checks audit_generation_bounded with agent_log_audit_progress_client::a_generation_has_one_to_160_bytes in agent_log_audit_unit::an_audit_resumes_only_from_its_exact_progress
}

}
