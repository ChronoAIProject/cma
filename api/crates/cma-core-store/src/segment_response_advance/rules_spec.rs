verus! {
    pub open spec fn capture_evidence_rule(checked_history: Option<bool>) -> bool {
        checked_history == Some(true)
    }

    pub open spec fn capture_disposition_rule(proven: bool, allowed: bool, result: AdvanceDisposition) -> bool {
        &&& ((result == AdvanceDisposition::SequenceConflict) <==> !proven)
        &&& ((result == AdvanceDisposition::Continue) <==> (proven && allowed))
    }

    pub open spec fn capture_gate_rule(
        sequence: u64, original: u64, revision: u64, original_revision: u64, allow_advance: bool, result: CaptureCheck,
    ) -> bool {
        match result {
            CaptureCheck::ReadHistory => sequence != original,
            CaptureCheck::RequireSameHead => sequence == original && (revision == original_revision || allow_advance),
            CaptureCheck::Keep => sequence == original && revision != original_revision && !allow_advance,
        }
    }

    pub open spec fn capture_read_rule(verified_prefix: bool, potentially_advanced: bool) -> bool {
        !(!verified_prefix || !potentially_advanced)
    }

    pub open spec fn capture_incompatible_rule(changed: bool, potentially_advanced: bool) -> bool {
        !(!changed || potentially_advanced)
    }

    pub open spec fn capture_continuation_rule(
        observed: CaptureObservation, allow_advance: bool, result: CaptureContinuation,
    ) -> bool {
        let refused = observed == (CaptureObservation::Head { same: false })
            || observed == (CaptureObservation::History { proven: false });
        &&& (result is SequenceConflict) == refused
        &&& (result is Unchanged) == (!refused && !(observed is History))
        &&& (result is Advanced) == (!refused && observed is History && allow_advance)
    }
}
