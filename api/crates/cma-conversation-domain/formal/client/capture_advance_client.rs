use cma_conversation_domain::capture_advance::{
    keeps_capture_lineage, may_advance_output, open_captured_batch, reads_transcript_prefix, same_output_head,
    CaptureBinding, CaptureLineage, CapturedBatch,
};
use cma_conversation_domain::capture_replay::CaptureHead;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn lineage() -> (same: CaptureLineage)
    ensures cma_conversation_domain::capture_advance::capture_lineage_rule(same, true),
{
    CaptureLineage { agent: true, owner: true, sandbox: true, workspace: true, worktree: true,
        creation_key: true, creation_fingerprint: true, created_at: true, creation_worktree: true,
        origin: true, capabilities: true, profile: true, deletion: true, conversation: true, generation: true }
}

fn head(revision: u64, last_seq: u64, status: AgentStatus) -> (head: CaptureHead)
    ensures head == (CaptureHead { revision, last_seq, active_turn: Some(3), status }),
{
    CaptureHead { revision, last_seq, active_turn: Some(3), status }
}

pub fn check_capture_lineage(same: CaptureLineage) {
    let any = keeps_capture_lineage(same);
    assert(any ==> same.agent && same.owner && same.conversation && same.generation);
    let whole = keeps_capture_lineage(lineage());
    let moved = keeps_capture_lineage(CaptureLineage { worktree: false, ..lineage() });
    let restarted = keeps_capture_lineage(CaptureLineage { generation: false, ..lineage() });
    assert(whole && !moved && !restarted); // checks capture_lineage_rule with capture_advance_client::check_capture_lineage in capture_advance::every_lineage_field_must_be_equal
}

pub fn check_same_output_head() {
    proof! { reveal_strlit("at"); }
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 9, AgentStatus::Working);
    let yes = || -> (valid: bool) ensures valid { true };
    let no = || -> (valid: bool) ensures !valid { false };
    let identical = same_output_head(true, before, before, "", lineage(), no);
    let later = same_output_head(false, before, after, "at", lineage(), yes);
    let broken = same_output_head(false, before, after, "at", lineage(), no);
    let other = same_output_head(false, before, after, "at", CaptureLineage { owner: false, ..lineage() }, yes);
    assert(identical && later && !broken && !other); // checks same_output_head_rule with capture_advance_client::check_same_output_head in capture_advance::a_later_record_keeps_the_head_only_with_lineage_and_validity
}

pub fn check_transcript_prefix() {
    let before = head(4, 9, AgentStatus::Working);
    let yes = || -> (valid: bool) ensures valid { true };
    let no = || -> (valid: bool) ensures !valid { false };
    let same = reads_transcript_prefix(true, before, before, lineage(), no);
    let appended = reads_transcript_prefix(false, before, head(4, 10, AgentStatus::Ready), lineage(), yes);
    let unmoved = reads_transcript_prefix(false, before, head(5, 9, AgentStatus::Ready), lineage(), yes);
    let older = reads_transcript_prefix(false, before, head(3, 10, AgentStatus::Ready), lineage(), yes);
    let broken = reads_transcript_prefix(false, before, head(4, 10, AgentStatus::Ready), lineage(), no);
    assert(same && appended && !unmoved && !older && !broken); // checks transcript_prefix_rule with capture_advance_client::check_transcript_prefix in capture_advance::a_prefix_needs_a_later_position_on_the_same_lineage
}

pub fn check_output_advance() {
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 11, AgentStatus::Working);
    let bound = CaptureBinding { conversation: true, generation: true };
    let possible = may_advance_output(Some(3), before, after, bound, lineage(), 2);
    let unasked = may_advance_output(None, before, after, bound, lineage(), 2);
    let unbound = may_advance_output(Some(3), before, after, CaptureBinding { conversation: false, generation: true }, lineage(), 2);
    let wide = may_advance_output(Some(3), before, after, bound, lineage(), 1);
    assert(possible && !unasked && !unbound && !wide); // checks output_advance_rule with capture_advance_client::check_output_advance in capture_advance::an_advance_needs_a_bound_turn_inside_the_window
}

pub fn check_captured_advance() {
    proof! { reveal_strlit("at"); }
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 11, AgentStatus::Working);
    let bound = CaptureBinding { conversation: true, generation: true };
    let yes = || -> (valid: bool) ensures valid { true };
    let no = || -> (valid: bool) ensures !valid { false };
    let replay = open_captured_batch(3, before, after, "at", bound, lineage(), 2, 8, yes);
    let missing = open_captured_batch(3, before, after, "at", bound, lineage(), 1, 8, yes);
    let broken = open_captured_batch(3, before, after, "at", bound, lineage(), 2, 8, no);
    let same = open_captured_batch(3, before, head(5, 9, AgentStatus::Working), "at", bound, lineage(), 0, 8, yes);
    let starting = open_captured_batch(3, head(4, 9, AgentStatus::Starting), after, "at", bound, lineage(), 2, 8, yes);
    assert(replay is Replay && same is SameHead && missing is Refused && broken is Refused && starting is Refused); // checks captured_advance_rule with capture_advance_client::check_captured_advance in capture_advance::a_batch_covers_the_exact_advance_of_a_live_agent
}

}
