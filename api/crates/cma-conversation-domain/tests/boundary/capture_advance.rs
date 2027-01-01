use cma_conversation_domain::capture_advance::{
    keeps_capture_lineage, may_advance_output, open_captured_batch, reads_transcript_prefix,
    same_output_head, CaptureBinding, CaptureLineage, CapturedBatch,
};
use cma_conversation_domain::capture_replay::CaptureHead;
use cma_sandbox_domain::status::AgentStatus;

const SAME: CaptureLineage = CaptureLineage {
    agent: true,
    owner: true,
    sandbox: true,
    workspace: true,
    worktree: true,
    creation_key: true,
    creation_fingerprint: true,
    created_at: true,
    creation_worktree: true,
    origin: true,
    capabilities: true,
    profile: true,
    deletion: true,
    conversation: true,
    generation: true,
};
const BOUND: CaptureBinding = CaptureBinding {
    conversation: true,
    generation: true,
};

fn head(revision: u64, last_seq: u64, status: AgentStatus) -> CaptureHead {
    CaptureHead {
        revision,
        last_seq,
        active_turn: Some(3),
        status,
    }
}

#[test]
fn every_lineage_field_must_be_equal() {
    assert!(keeps_capture_lineage(SAME));
    for change in [
        |same: &mut CaptureLineage| same.agent = false,
        |same: &mut CaptureLineage| same.owner = false,
        |same: &mut CaptureLineage| same.sandbox = false,
        |same: &mut CaptureLineage| same.workspace = false,
        |same: &mut CaptureLineage| same.worktree = false,
        |same: &mut CaptureLineage| same.creation_key = false,
        |same: &mut CaptureLineage| same.creation_fingerprint = false,
        |same: &mut CaptureLineage| same.created_at = false,
        |same: &mut CaptureLineage| same.creation_worktree = false,
        |same: &mut CaptureLineage| same.origin = false,
        |same: &mut CaptureLineage| same.capabilities = false,
        |same: &mut CaptureLineage| same.profile = false,
        |same: &mut CaptureLineage| same.deletion = false,
        |same: &mut CaptureLineage| same.conversation = false,
        |same: &mut CaptureLineage| same.generation = false,
    ] {
        let mut other = SAME;
        change(&mut other);
        assert!(!keeps_capture_lineage(other));
    }
}

#[test]
fn a_later_record_keeps_the_head_only_with_lineage_and_validity() {
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 9, AgentStatus::Working);
    let unread = || -> bool { panic!("the conversation is read only for a kept head") };
    assert!(same_output_head(true, before, before, "", SAME, unread));
    assert!(same_output_head(false, before, after, "at", SAME, || true));
    assert!(!same_output_head(false, before, after, "at", SAME, || {
        false
    }));
    assert!(!same_output_head(false, before, before, "at", SAME, unread));
    let moved = CaptureLineage {
        worktree: false,
        ..SAME
    };
    assert!(!same_output_head(false, before, after, "at", moved, unread));
}

#[test]
fn a_prefix_needs_a_later_position_on_the_same_lineage() {
    let before = head(4, 9, AgentStatus::Working);
    let reads = |after, valid: bool| reads_transcript_prefix(false, before, after, SAME, || valid);
    assert!(reads_transcript_prefix(true, before, before, SAME, || {
        false
    }));
    assert!(reads(head(4, 10, AgentStatus::Ready), true));
    assert!(!reads(head(4, 10, AgentStatus::Ready), false));
    assert!(!reads(head(5, 9, AgentStatus::Ready), true));
    assert!(!reads(head(3, 10, AgentStatus::Ready), true));
}

#[test]
fn an_advance_needs_a_bound_turn_inside_the_window() {
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 11, AgentStatus::Working);
    assert!(may_advance_output(Some(3), before, after, BOUND, SAME, 2));
    assert!(!may_advance_output(None, before, after, BOUND, SAME, 2));
    assert!(!may_advance_output(Some(4), before, after, BOUND, SAME, 2));
    assert!(!may_advance_output(Some(3), before, after, BOUND, SAME, 1));
    for bound in [
        CaptureBinding {
            conversation: false,
            ..BOUND
        },
        CaptureBinding {
            generation: false,
            ..BOUND
        },
    ] {
        assert!(!may_advance_output(Some(3), before, after, bound, SAME, 2));
    }
}

#[test]
fn a_batch_covers_the_exact_advance_of_a_live_agent() {
    let before = head(4, 9, AgentStatus::Working);
    let after = head(5, 11, AgentStatus::Working);
    let open = |before, after, updated_at, rows, valid: bool| {
        open_captured_batch(3, before, after, updated_at, BOUND, SAME, rows, 8, || valid)
    };
    assert_eq!(open(before, after, "at", 2, true), CapturedBatch::Replay);
    assert_eq!(open(before, after, "at", 1, true), CapturedBatch::Refused);
    assert_eq!(open(before, after, "", 2, true), CapturedBatch::Refused);
    assert_eq!(open(before, after, "at", 2, false), CapturedBatch::Refused);
    let kept = head(5, 9, AgentStatus::Working);
    assert_eq!(open(before, kept, "at", 0, true), CapturedBatch::SameHead);
    let starting = head(4, 9, AgentStatus::Starting);
    assert_eq!(open(starting, after, "at", 2, true), CapturedBatch::Refused);
    assert_eq!(open(starting, kept, "at", 0, true), CapturedBatch::SameHead);
}
