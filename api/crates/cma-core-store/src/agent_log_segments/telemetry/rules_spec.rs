use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn segment_phase_start_rule(phase: &str, rollover: bool, start: PhaseStart) -> bool {
    &&& start.in_flight == (phase@ == "reconcile"@)
    &&& start.rollover@ == if rollover { "yes"@ } else { "no"@ }
}

pub open spec fn segment_work_outcome_rule(result: WorkResult, outcome: &str) -> bool {
    outcome@ == match result {
        WorkResult::Done => "ok"@,
        WorkResult::Recorded => "recorded"@,
        WorkResult::Unknown => "unknown"@,
        WorkResult::Conflict => "conflict"@,
        WorkResult::SequenceConflict => "conflict"@,
        WorkResult::Corrupt => "integrity"@,
        WorkResult::Unavailable => "unavailable"@,
        WorkResult::OtherRefusal => "refused"@,
        WorkResult::Driver => "driver"@,
    }
}

pub open spec fn segment_evidence_lag_rule(through: i64, expected: i64, lag: (u64, &str)) -> bool {
    if through > expected {
        lag.0 == through - expected && lag.1@ == "ahead"@
    } else {
        lag.0 == expected - through && lag.1@ == "behind"@
    }
}

}
