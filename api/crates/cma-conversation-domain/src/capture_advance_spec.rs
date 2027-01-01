use crate::capture_replay::{capture_head_kept_rule, capture_open_rule};
use crate::capture_window::{capture_window_rule, captured_batch_rule, captured_turn_rule};

verus! {

pub open spec fn unchanged_lineage() -> CaptureLineage {
    CaptureLineage {
        agent: true, owner: true, sandbox: true, workspace: true, worktree: true,
        creation_key: true, creation_fingerprint: true, created_at: true, creation_worktree: true,
        origin: true, capabilities: true, profile: true, deletion: true, conversation: true, generation: true,
    }
}

pub open spec fn capture_lineage_rule(same: CaptureLineage, kept: bool) -> bool {
    kept == (same == unchanged_lineage())
}

#[verifier::prophetic]
pub open spec fn capture_validity_has_one_answer<V: FnOnce() -> bool>(valid: V) -> bool {
    &&& valid.requires(())
    &&& (valid.ensures((), true) || valid.ensures((), false))
    &&& !(valid.ensures((), true) && valid.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn same_output_head_has_one_answer<V: FnOnce() -> bool>(
    identical: bool, before: CaptureHead, after: CaptureHead, updated_at: &str,
    lineage: CaptureLineage, valid: V,
) -> bool {
    (!identical && capture_head_kept_rule(before, after, updated_at, true) && lineage == unchanged_lineage())
        ==> capture_validity_has_one_answer(valid)
}

#[verifier::prophetic]
pub open spec fn transcript_prefix_has_one_answer<V: FnOnce() -> bool>(
    same_head: bool, before: CaptureHead, after: CaptureHead, lineage: CaptureLineage, valid: V,
) -> bool {
    (!same_head && before.last_seq < after.last_seq && before.revision <= after.revision
        && lineage == unchanged_lineage()) ==> capture_validity_has_one_answer(valid)
}

#[verifier::prophetic]
pub open spec fn same_output_head_rule<V: FnOnce() -> bool>(
    identical: bool, before: CaptureHead, after: CaptureHead, updated_at: &str,
    lineage: CaptureLineage, valid: V, same: bool,
) -> bool {
    let continued = capture_head_kept_rule(before, after, updated_at, true) && lineage == unchanged_lineage();
    if same {
        identical || (continued && valid.ensures((), true))
    } else {
        !identical && (continued ==> valid.ensures((), false))
    }
}

#[verifier::prophetic]
pub open spec fn transcript_prefix_rule<V: FnOnce() -> bool>(
    same_head: bool, before: CaptureHead, after: CaptureHead, lineage: CaptureLineage, valid: V, readable: bool,
) -> bool {
    let later = before.last_seq < after.last_seq && before.revision <= after.revision
        && lineage == unchanged_lineage();
    if readable {
        same_head || (later && valid.ensures((), true))
    } else {
        !same_head && (later ==> valid.ensures((), false))
    }
}

pub open spec fn bound_turn(turn: u64, before: CaptureHead, bound: CaptureBinding, lineage: CaptureLineage) -> bool {
    captured_turn_rule(turn, before.last_seq, before.active_turn, true)
        && bound == (CaptureBinding { conversation: true, generation: true })
        && lineage == unchanged_lineage()
}

pub open spec fn output_advance_rule(
    turn: Option<u64>, before: CaptureHead, after: CaptureHead, bound: CaptureBinding,
    lineage: CaptureLineage, max_entries: u64, possible: bool,
) -> bool {
    possible == (turn is Some && bound_turn(turn->0, before, bound, lineage)
        && capture_window_rule(before.revision, after.revision, before.last_seq, after.last_seq, max_entries, true))
}

/// The batch checks validity before it considers the current Agent status.
#[verifier::prophetic]
pub open spec fn captured_batch_has_one_answer<V: FnOnce() -> bool>(
    turn: u64, before: CaptureHead, after: CaptureHead, updated_at: &str, bound: CaptureBinding,
    lineage: CaptureLineage, rows: u64, max_entries: u64, valid: V,
) -> bool {
    (bound_turn(turn, before, bound, lineage) && updated_at@.len() > 0
        && captured_batch_rule(before.revision, after.revision, before.last_seq, after.last_seq, rows, max_entries, true))
        ==> capture_validity_has_one_answer(valid)
}

#[verifier::prophetic]
pub open spec fn captured_advance_rule<V: FnOnce() -> bool>(
    turn: u64, before: CaptureHead, after: CaptureHead, updated_at: &str, bound: CaptureBinding,
    lineage: CaptureLineage, rows: u64, max_entries: u64, valid: V, batch: CapturedBatch,
) -> bool {
    let exact = bound_turn(turn, before, bound, lineage) && updated_at@.len() > 0
        && captured_batch_rule(before.revision, after.revision, before.last_seq, after.last_seq, rows, max_entries, true);
    let live = capture_open_rule(before.status, true);
    match batch {
        CapturedBatch::SameHead => exact && valid.ensures((), true) && rows == 0,
        CapturedBatch::Replay => exact && valid.ensures((), true) && rows > 0 && live,
        CapturedBatch::Refused => (exact && (rows == 0 || live)) ==> valid.ensures((), false),
    }
}

}
