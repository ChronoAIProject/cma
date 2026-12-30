verus! {
    pub open spec fn capture_evidence_rule(turn: Option<u64>, exact_history: bool) -> bool {
        !(turn.is_none() || !exact_history)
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
}
