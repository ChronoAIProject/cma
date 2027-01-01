verus! {

// Each binding diagnostic stage retains its exact fixed log label.
pub open spec fn binding_stage_name(stage: Stage, name: &str) -> bool {
    &&& (stage is DurableRead) == (name@ == "durable_read"@)
    &&& (stage is Adoption) == (name@ == "adoption"@)
    &&& (stage is NativeIdentity) == (name@ == "native_identity"@)
    &&& (stage is NativeReadiness) == (name@ == "native_readiness"@)
    &&& (stage is NativeAssignment) == (name@ == "native_assignment"@)
    &&& (stage is TransportWait) == (name@ == "transport_wait"@)
    &&& (stage is Status) == (name@ == "status"@)
    &&& (stage is FinalLossObservation) == (name@ == "final_loss_observation"@)
    &&& (stage is InterruptionObservation) == (name@ == "interruption_observation"@)
    &&& (stage is Transaction) == (name@ == "transaction"@)
}

// Each binding diagnostic outcome retains its exact fixed log label.
pub open spec fn binding_outcome_name(outcome: Outcome, name: &str) -> bool {
    &&& (outcome is Complete) == (name@ == "complete"@)
    &&& (outcome is Absent) == (name@ == "absent"@)
    &&& (outcome is Refused) == (name@ == "refused"@)
    &&& (outcome is Unavailable) == (name@ == "unavailable"@)
    &&& (outcome is Capacity) == (name@ == "capacity"@)
    &&& (outcome is Conflict) == (name@ == "conflict"@)
    &&& (outcome is Corrupt) == (name@ == "corrupt"@)
    &&& (outcome is Superseded) == (name@ == "superseded"@)
    &&& (outcome is NotEligible) == (name@ == "not_eligible"@)
    &&& (outcome is RecoveryScheduled) == (name@ == "recovery_scheduled"@)
    &&& (outcome is Failed) == (name@ == "failed"@)
    &&& (outcome is Deadline) == (name@ == "deadline"@)
    &&& (outcome is Cancelled) == (name@ == "cancelled"@)
}


pub open spec fn binding_timing_outcome_rule(deadline_elapsed: bool, result: Outcome) -> bool {
    &&& deadline_elapsed ==> result is Deadline
    &&& !deadline_elapsed ==> result is Cancelled
}
}
