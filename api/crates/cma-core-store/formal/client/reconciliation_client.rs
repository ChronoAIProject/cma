use cma_core_store::agent_commands::{
    legacy_evidence::rules::LogFailure,
    reconciliation::rules::{
        command_fold, command_is_open, ended_evidence, failure_is_final, first_message_awaits, fold_fence, fold_reason,
        fold_result, fold_write, lane_damage, message_was_interrupted, read_refusal, refusal_blocks, retry_proof_step,
        stop_step, turn_is_kept, CommandFold, EndedEvidence, EndedMessage, FoldFence, FoldReason, FoldResult, FoldWrite,
        LaneDamage, ReadRefusal, RetryProof, StopStep, StoredCommand,
    },
};
use vstd::prelude::*;

verus! {
    pub fn an_open_command_is_folded(sent: bool, ended: bool, blocked: bool, unchecked: bool) {
        let open = command_is_open(StoredCommand { sent, ended, blocked, unchecked });
        assert(open == (sent && !ended && (!blocked || unchecked))); // checks open_command_rule with reconciliation_client::an_open_command_is_folded in reconciliation::an_open_command_is_folded
    }

    pub fn a_gap_asks_for_another_attempt() {
        let gap = read_refusal(LogFailure::Gap);
        let conflict = read_refusal(LogFailure::Conflict);
        let corrupt = read_refusal(LogFailure::Corrupt);
        let capacity = read_refusal(LogFailure::Capacity);
        let missing = read_refusal(LogFailure::NotFound);
        let other = read_refusal(LogFailure::Other);
        assert(gap == ReadRefusal::Conflict && conflict == ReadRefusal::Conflict && corrupt == ReadRefusal::Corrupt && capacity == ReadRefusal::Unavailable && missing == ReadRefusal::Unavailable && other == ReadRefusal::Unavailable); // checks read_refusal_rule with reconciliation_client::a_gap_asks_for_another_attempt in reconciliation::a_gap_asks_for_another_attempt
    }

    pub fn only_damage_blocks_a_command(stop: bool) {
        let damaged = refusal_blocks(ReadRefusal::Corrupt, stop);
        let changed = refusal_blocks(ReadRefusal::Conflict, stop);
        let absent = refusal_blocks(ReadRefusal::Unavailable, stop);
        assert(damaged && changed == stop && !absent); // checks blocking_refusal_rule with reconciliation_client::only_damage_blocks_a_command in reconciliation::only_damage_blocks_a_command
    }

    pub fn a_damaged_lane_names_its_counters() {
        let counters = lane_damage(true);
        let record = lane_damage(false);
        assert(counters == LaneDamage::Counters && record == LaneDamage::Record); // checks lane_damage_rule with reconciliation_client::a_damaged_lane_names_its_counters in reconciliation::a_damaged_lane_names_its_counters
    }

    pub fn a_deferred_start_needs_its_owner(owned: bool, has_owner: bool) {
        let ordinary = retry_proof_step(false, owned, has_owner);
        let deferred = retry_proof_step(true, owned, has_owner);
        assert(ordinary == RetryProof::Without && (deferred == RetryProof::MissingOwner) == (owned && !has_owner) && (deferred == RetryProof::Read) == (!owned || has_owner)); // checks retry_proof_rule with reconciliation_client::a_deferred_start_needs_its_owner in reconciliation::a_deferred_start_needs_its_owner
    }

    pub fn a_missed_stop_is_settled_first(missed_end: bool) {
        let message = command_fold(false, missed_end);
        let missed = command_fold(true, true);
        let pending = command_fold(true, false);
        assert(message == CommandFold::Command && missed == CommandFold::EndedStop && pending == CommandFold::PendingStop); // checks command_fold_rule with reconciliation_client::a_missed_stop_is_settled_first in reconciliation::a_missed_stop_is_settled_first
    }

    pub fn a_refused_fold_names_its_cause(legacy: bool, recorded_loss: bool) {
        let deferred = fold_reason(true, legacy, recorded_loss);
        let other = fold_reason(false, legacy, recorded_loss);
        assert(deferred == FoldReason::Continuation && (other == FoldReason::Evidence) == (legacy && !recorded_loss) && (other == FoldReason::Fold) == (!legacy || recorded_loss)); // checks fold_reason_rule with reconciliation_client::a_refused_fold_names_its_cause in reconciliation::a_refused_fold_names_its_cause
    }

    pub fn only_a_failed_command_has_a_final_failure(failed: bool, never_written: bool, runtime_lost: bool) {
        let is_final = failure_is_final(failed, never_written, runtime_lost);
        assert(is_final == (failed && (never_written || runtime_lost))); // checks final_failure_rule with reconciliation_client::only_a_failed_command_has_a_final_failure in reconciliation::only_a_failed_command_has_a_final_failure
    }

    pub fn a_recorded_loss_is_checked_once(stop: bool, unchecked: bool) {
        let failed = stop_step(true, stop, true, unchecked);
        let recorded = stop_step(false, stop, true, unchecked);
        let open = stop_step(false, stop, false, unchecked);
        assert(failed == StopStep::Continue && (recorded == StopStep::ConfirmCheck) == unchecked && (recorded == StopStep::KeepLoss) == !unchecked && (open == StopStep::CheckTarget) == stop && (open == StopStep::Continue) == !stop); // checks stop_step_rule with reconciliation_client::a_recorded_loss_is_checked_once in reconciliation::a_recorded_loss_is_checked_once
    }

    pub fn a_deferred_start_always_holds_its_agent(changed: bool) {
        let deferred = fold_fence(true, changed);
        let other = fold_fence(false, changed);
        assert(deferred == FoldFence::DeferredStart && (other == FoldFence::Command) == changed && (other == FoldFence::Without) == !changed); // checks fold_fence_rule with reconciliation_client::a_deferred_start_always_holds_its_agent in reconciliation::a_deferred_start_always_holds_its_agent
    }

    pub fn an_unchanged_lane_is_not_written(same_lane: bool) {
        let unchanged = fold_write(false, same_lane);
        let changed = fold_write(true, same_lane);
        assert(unchanged == FoldWrite::Without && (changed == FoldWrite::Command) == same_lane && (changed == FoldWrite::CommandAndLane) == !same_lane); // checks fold_write_rule with reconciliation_client::an_unchanged_lane_is_not_written in reconciliation::an_unchanged_lane_is_not_written
    }

    pub fn an_ended_command_is_settled(ended: bool) {
        let unchanged = fold_result(false, ended);
        let changed = fold_result(true, ended);
        assert(unchanged == FoldResult::Unchanged && (changed == FoldResult::Settled) == ended && (changed == FoldResult::Advanced) == !ended); // checks fold_result_rule with reconciliation_client::an_ended_command_is_settled in reconciliation::an_ended_command_is_settled
    }

    pub fn only_an_open_bound_message_awaits_its_end(failed: bool, ended: bool, bound: bool) {
        let published = first_message_awaits(Some(failed), Some(ended), bound);
        let asked = first_message_awaits(None, Some(ended), bound);
        let absent = first_message_awaits(None, None, bound);
        assert(published == (failed && !ended && bound) && asked == (!ended && bound) && !absent); // checks awaiting_first_message_rule with reconciliation_client::only_an_open_bound_message_awaits_its_end in reconciliation::only_an_open_bound_message_awaits_its_end
    }

    pub fn a_first_message_keeps_its_turn(sent: u64, turn: u64) {
        let both = turn_is_kept(Some(sent), Some(turn));
        let neither = turn_is_kept(None, None);
        let unsent = turn_is_kept(None, Some(turn));
        let unnamed = turn_is_kept(Some(sent), None);
        assert(both == (sent == turn) && neither && !unsent && !unnamed); // checks kept_turn_rule with reconciliation_client::a_first_message_keeps_its_turn in reconciliation::a_first_message_keeps_its_turn
    }

    pub fn a_first_message_ends_with_its_turn_or_runtime(kept_turn: bool, has_failure: bool, runtime_lost: bool) {
        let cancelled = message_was_interrupted(EndedMessage { kept_turn, cancelled: true, failed: false, has_failure, runtime_lost });
        let failed = message_was_interrupted(EndedMessage { kept_turn, cancelled: false, failed: true, has_failure, runtime_lost });
        let completed = message_was_interrupted(EndedMessage { kept_turn, cancelled: false, failed: false, has_failure, runtime_lost });
        assert(cancelled == (kept_turn && !has_failure) && failed == (kept_turn && runtime_lost) && !completed); // checks interrupted_first_message_rule with reconciliation_client::a_first_message_ends_with_its_turn_or_runtime in reconciliation::a_first_message_ends_with_its_turn_or_runtime
    }

    pub fn an_earlier_end_is_read_again(same: bool) {
        let settled = ended_evidence(true, Some(same));
        let unread = ended_evidence(false, None);
        let read = ended_evidence(false, Some(same));
        assert(settled == EndedEvidence::Accept && unread == EndedEvidence::Read && (read == EndedEvidence::Accept) == same && (read == EndedEvidence::Conflict) == !same); // checks ended_evidence_rule with reconciliation_client::an_earlier_end_is_read_again in reconciliation::an_earlier_end_is_read_again
    }
}
