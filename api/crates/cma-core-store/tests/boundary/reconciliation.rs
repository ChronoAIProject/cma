use cma_core_store::agent_commands::{
    legacy_evidence::rules::LogFailure,
    reconciliation::{
        rules::{
            command_fold, command_is_open, ended_evidence, failure_is_final, first_message_awaits,
            fold_fence, fold_reason, fold_result, fold_write, lane_damage, message_was_interrupted,
            read_refusal, refusal_blocks, retry_proof_step, stop_step, turn_is_kept, CommandFold,
            EndedEvidence, EndedMessage, FoldFence, FoldReason, FoldResult, FoldWrite, LaneDamage,
            ReadRefusal, RetryProof, StopStep, StoredCommand,
        },
        store_refusal,
    },
};
use layer2_core::sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError};

const BOTH: [bool; 2] = [false, true];

#[test]
fn an_open_command_is_folded() {
    let row = |sent, ended, blocked, unchecked| {
        command_is_open(StoredCommand {
            sent,
            ended,
            blocked,
            unchecked,
        })
    };
    assert!(row(true, false, false, false));
    assert!(row(true, false, false, true));
    assert!(row(true, false, true, true));
    assert!(!row(true, false, true, false));
    for blocked in BOTH {
        for unchecked in BOTH {
            assert!(!row(false, false, blocked, unchecked));
            assert!(!row(false, true, blocked, unchecked));
            assert!(!row(true, true, blocked, unchecked));
        }
    }
}

#[test]
fn a_gap_asks_for_another_attempt() {
    for (failure, refusal) in [
        (LogFailure::Gap, ReadRefusal::Conflict),
        (LogFailure::Conflict, ReadRefusal::Conflict),
        (LogFailure::Corrupt, ReadRefusal::Corrupt),
        (LogFailure::Capacity, ReadRefusal::Unavailable),
        (LogFailure::NotFound, ReadRefusal::Unavailable),
        (LogFailure::Other, ReadRefusal::Unavailable),
    ] {
        assert_eq!(read_refusal(failure), refusal);
    }
    for (stored, refusal) in [
        (SandboxStoreError::Conflict, CommandLedgerError::Conflict),
        (
            SandboxStoreError::SequenceConflict,
            CommandLedgerError::Conflict,
        ),
        (
            SandboxStoreError::CaptureAdvanced,
            CommandLedgerError::Conflict,
        ),
        (
            SandboxStoreError::Corrupt("row".into()),
            CommandLedgerError::Corrupt,
        ),
        (SandboxStoreError::NotFound, CommandLedgerError::Unavailable),
        (
            SandboxStoreError::AgentLogCapacityExceeded,
            CommandLedgerError::Unavailable,
        ),
        (
            SandboxStoreError::Duplicate,
            CommandLedgerError::Unavailable,
        ),
    ] {
        assert_eq!(store_refusal(stored), refusal);
    }
}

#[test]
fn only_damage_blocks_a_command() {
    for stop in BOTH {
        assert!(refusal_blocks(ReadRefusal::Corrupt, stop));
        assert_eq!(refusal_blocks(ReadRefusal::Conflict, stop), stop);
        assert!(!refusal_blocks(ReadRefusal::Unavailable, stop));
    }
}

#[test]
fn a_damaged_lane_names_its_counters() {
    assert_eq!(lane_damage(true), LaneDamage::Counters);
    assert_eq!(lane_damage(false), LaneDamage::Record);
}

#[test]
fn a_deferred_start_needs_its_owner() {
    for owned in BOTH {
        for has_owner in BOTH {
            assert_eq!(
                retry_proof_step(false, owned, has_owner),
                RetryProof::Without
            );
        }
        assert_eq!(retry_proof_step(true, owned, true), RetryProof::Read);
    }
    assert_eq!(retry_proof_step(true, false, false), RetryProof::Read);
    assert_eq!(
        retry_proof_step(true, true, false),
        RetryProof::MissingOwner
    );
}

#[test]
fn a_missed_stop_is_settled_first() {
    assert_eq!(command_fold(true, true), CommandFold::EndedStop);
    assert_eq!(command_fold(true, false), CommandFold::PendingStop);
    assert_eq!(command_fold(false, true), CommandFold::Command);
    assert_eq!(command_fold(false, false), CommandFold::Command);
}

#[test]
fn a_refused_fold_names_its_cause() {
    for legacy in BOTH {
        for recorded_loss in BOTH {
            assert_eq!(
                fold_reason(true, legacy, recorded_loss),
                FoldReason::Continuation
            );
        }
    }
    assert_eq!(fold_reason(false, true, false), FoldReason::Evidence);
    assert_eq!(fold_reason(false, true, true), FoldReason::Fold);
    assert_eq!(fold_reason(false, false, false), FoldReason::Fold);
    assert_eq!(fold_reason(false, false, true), FoldReason::Fold);
}

#[test]
fn only_a_failed_command_has_a_final_failure() {
    for never_written in BOTH {
        for runtime_lost in BOTH {
            assert!(!failure_is_final(false, never_written, runtime_lost));
        }
    }
    assert!(failure_is_final(true, true, false));
    assert!(failure_is_final(true, false, true));
    assert!(!failure_is_final(true, false, false));
}

#[test]
fn a_recorded_loss_is_checked_once() {
    for stop in BOTH {
        for unchecked in BOTH {
            for recorded_loss in BOTH {
                assert_eq!(
                    stop_step(true, stop, recorded_loss, unchecked),
                    StopStep::Continue
                );
            }
        }
        assert_eq!(stop_step(false, stop, true, true), StopStep::ConfirmCheck);
        assert_eq!(stop_step(false, stop, true, false), StopStep::KeepLoss);
    }
    for unchecked in BOTH {
        assert_eq!(
            stop_step(false, true, false, unchecked),
            StopStep::CheckTarget
        );
        assert_eq!(
            stop_step(false, false, false, unchecked),
            StopStep::Continue
        );
    }
}

#[test]
fn a_deferred_start_always_holds_its_agent() {
    assert_eq!(fold_fence(true, true), FoldFence::DeferredStart);
    assert_eq!(fold_fence(true, false), FoldFence::DeferredStart);
    assert_eq!(fold_fence(false, true), FoldFence::Command);
    assert_eq!(fold_fence(false, false), FoldFence::Without);
}

#[test]
fn an_unchanged_lane_is_not_written() {
    assert_eq!(fold_write(true, true), FoldWrite::Command);
    assert_eq!(fold_write(true, false), FoldWrite::CommandAndLane);
    assert_eq!(fold_write(false, true), FoldWrite::Without);
    assert_eq!(fold_write(false, false), FoldWrite::Without);
}

#[test]
fn an_ended_command_is_settled() {
    assert_eq!(fold_result(true, true), FoldResult::Settled);
    assert_eq!(fold_result(true, false), FoldResult::Advanced);
    assert_eq!(fold_result(false, true), FoldResult::Unchanged);
    assert_eq!(fold_result(false, false), FoldResult::Unchanged);
}

#[test]
fn only_an_open_bound_message_awaits_its_end() {
    assert!(first_message_awaits(Some(true), Some(false), true));
    assert!(first_message_awaits(None, Some(false), true));
    assert!(!first_message_awaits(Some(false), Some(false), true));
    for published in [None, Some(true)] {
        assert!(!first_message_awaits(published, Some(true), true));
        assert!(!first_message_awaits(published, None, true));
        assert!(!first_message_awaits(published, Some(false), false));
    }
}

#[test]
fn a_first_message_keeps_its_turn() {
    assert!(turn_is_kept(Some(7), Some(7)));
    assert!(turn_is_kept(None, None));
    assert!(!turn_is_kept(Some(7), Some(8)));
    assert!(!turn_is_kept(None, Some(7)));
    assert!(!turn_is_kept(Some(7), None));
}

#[test]
fn a_first_message_ends_with_its_turn_or_runtime() {
    let message = |kept_turn, cancelled, failed, has_failure, runtime_lost| {
        message_was_interrupted(EndedMessage {
            kept_turn,
            cancelled,
            failed,
            has_failure,
            runtime_lost,
        })
    };
    let ended = |cancelled, failed, has_failure, runtime_lost| {
        message(true, cancelled, failed, has_failure, runtime_lost)
    };
    assert!(!message(false, true, false, false, false));
    assert!(!message(false, false, true, true, true));
    assert!(ended(true, false, false, false));
    assert!(ended(false, true, true, true));
    assert!(!ended(true, false, true, false));
    assert!(!ended(true, false, true, true));
    assert!(!ended(false, true, true, false));
    assert!(!ended(false, true, false, false));
    assert!(!ended(false, false, false, false));
    assert!(!ended(false, false, true, true));
}

#[test]
fn an_earlier_end_is_read_again() {
    for same_end in [None, Some(false), Some(true)] {
        assert_eq!(ended_evidence(true, same_end), EndedEvidence::Accept);
    }
    assert_eq!(ended_evidence(false, None), EndedEvidence::Read);
    assert_eq!(ended_evidence(false, Some(true)), EndedEvidence::Accept);
    assert_eq!(ended_evidence(false, Some(false)), EndedEvidence::Conflict);
}
