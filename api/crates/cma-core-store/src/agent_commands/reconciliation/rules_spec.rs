verus! {
    pub open spec fn open_command_rule(row: StoredCommand, open: bool) -> bool {
        open <==> {
            &&& row.sent
            &&& !row.ended
            &&& !row.blocked || row.unchecked
        }
    }

    pub open spec fn read_refusal_rule(failure: LogFailure, refusal: ReadRefusal) -> bool {
        refusal == match failure {
            LogFailure::Gap => ReadRefusal::Conflict,
            LogFailure::Conflict => ReadRefusal::Conflict,
            LogFailure::Corrupt => ReadRefusal::Corrupt,
            LogFailure::Capacity => ReadRefusal::Unavailable,
            LogFailure::NotFound => ReadRefusal::Unavailable,
            LogFailure::Other => ReadRefusal::Unavailable,
        }
    }

    pub open spec fn blocking_refusal_rule(refusal: ReadRefusal, stop: bool, blocks: bool) -> bool {
        blocks <==> refusal == ReadRefusal::Corrupt || (stop && refusal == ReadRefusal::Conflict)
    }

    pub open spec fn lane_damage_rule(invalid_counters: bool, damage: LaneDamage) -> bool {
        damage == if invalid_counters { LaneDamage::Counters } else { LaneDamage::Record }
    }

    pub open spec fn retry_proof_rule(deferred: bool, owned: bool, has_owner: bool, step: RetryProof) -> bool {
        step == if !deferred {
            RetryProof::Without
        } else if owned && !has_owner {
            RetryProof::MissingOwner
        } else {
            RetryProof::Read
        }
    }

    pub open spec fn command_fold_rule(stop: bool, missed_end: bool, fold: CommandFold) -> bool {
        fold == if stop && missed_end {
            CommandFold::EndedStop
        } else if stop {
            CommandFold::PendingStop
        } else {
            CommandFold::Command
        }
    }

    pub open spec fn fold_reason_rule(deferred: bool, legacy: bool, recorded_loss: bool, reason: FoldReason) -> bool {
        reason == if deferred {
            FoldReason::Continuation
        } else if legacy && !recorded_loss {
            FoldReason::Evidence
        } else {
            FoldReason::Fold
        }
    }

    pub open spec fn final_failure_rule(failed: bool, never_written: bool, runtime_lost: bool, is_final: bool) -> bool {
        is_final <==> failed && (never_written || runtime_lost)
    }

    pub open spec fn stop_step_rule(final_failure: bool, stop: bool, recorded_loss: bool, unchecked: bool, step: StopStep) -> bool {
        step == if final_failure {
            StopStep::Continue
        } else if recorded_loss && unchecked {
            StopStep::ConfirmCheck
        } else if recorded_loss {
            StopStep::KeepLoss
        } else if stop {
            StopStep::CheckTarget
        } else {
            StopStep::Continue
        }
    }

    pub open spec fn fold_fence_rule(deferred: bool, changed: bool, fence: FoldFence) -> bool {
        fence == if deferred {
            FoldFence::DeferredStart
        } else if changed {
            FoldFence::Command
        } else {
            FoldFence::Without
        }
    }

    pub open spec fn fold_write_rule(changed: bool, same_lane: bool, write: FoldWrite) -> bool {
        write == if changed && same_lane {
            FoldWrite::Command
        } else if changed {
            FoldWrite::CommandAndLane
        } else {
            FoldWrite::Without
        }
    }

    pub open spec fn fold_result_rule(changed: bool, ended: bool, result: FoldResult) -> bool {
        result == if changed && ended {
            FoldResult::Settled
        } else if changed {
            FoldResult::Advanced
        } else {
            FoldResult::Unchanged
        }
    }

    pub open spec fn awaiting_first_message_rule(published_failure: Option<bool>, ended: Option<bool>, bound: bool, awaits: bool) -> bool {
        awaits <==> {
            &&& published_failure is None || published_failure == Some(true)
            &&& ended == Some(false)
            &&& bound
        }
    }

    pub open spec fn kept_turn_rule(sent: Option<u64>, turn: Option<u64>, kept: bool) -> bool {
        kept <==> sent == turn
    }

    pub open spec fn interrupted_first_message_rule(message: EndedMessage, interrupted: bool) -> bool {
        interrupted <==> message.kept_turn && ((message.cancelled && !message.has_failure) || (message.failed && message.runtime_lost))
    }

    pub open spec fn ended_evidence_rule(settled: bool, same_end: Option<bool>, step: EndedEvidence) -> bool {
        step == if settled {
            EndedEvidence::Accept
        } else {
            match same_end {
                None => EndedEvidence::Read,
                Some(same) => if same { EndedEvidence::Accept } else { EndedEvidence::Conflict },
            }
        }
    }
}
