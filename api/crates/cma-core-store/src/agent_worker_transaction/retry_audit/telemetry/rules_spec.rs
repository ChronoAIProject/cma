verus! {

pub open spec fn decision_label_rule(decision: ReadDecision, result: &str) -> bool {
    match decision {
        ReadDecision::FlagDisabled => result@ == "flag_disabled"@,
        ReadDecision::CohortExcluded => result@ == "cohort_excluded"@,
        ReadDecision::FullRequired => result@ == "full_required"@,
        ReadDecision::AuditDue => result@ == "audit_due"@,
        ReadDecision::Proof => result@ == "proof"@,
        ReadDecision::ProofFallback => result@ == "proof_fallback"@,
        ReadDecision::ProofError => result@ == "proof_error"@,
        ReadDecision::ConflictReuse => result@ == "conflict_reuse"@,
        ReadDecision::MarkerConflict => result@ == "marker_conflict"@,
    }
}

pub open spec fn outcome_label_rule(outcome: Verification, result: &str) -> bool {
    match outcome {
        Verification::CompletedFull => result@ == "completed_full"@,
        Verification::SkippedProof => result@ == "skipped_proof"@,
        Verification::SkippedConflictReuse => result@ == "skipped_conflict_reuse"@,
    }
}

pub open spec fn close_labels_rule(enabled: bool, selected: bool, result: (&str, &str)) -> bool {
    &&& result.0@ == if enabled { "on"@ } else { "off"@ }
    &&& result.1@ == if selected { "included"@ } else { "excluded"@ }
}

pub open spec fn settlement_step_rule(step: WorkerStep<'_>, result: Option<&str>) -> bool {
    match step {
        WorkerStep::CapacitySettlement(name) => result == Some(name),
        WorkerStep::Other(_) => result is None,
    }
}

pub open spec fn step_name_rule(step: WorkerStep<'_>, result: &str) -> bool {
    match step {
        WorkerStep::CapacitySettlement(name) => result == name,
        WorkerStep::Other(name) => result == name,
    }
}

pub open spec fn fallback_reason_rule<V>(
    stored: Option<&V>, proof: Option<ProofPosition>, current: ProofPosition, result: &str,
) -> bool {
    result@ == match (proof, stored) {
        (None, None) => "missing"@,
        (None, Some(_)) => "unsupported"@,
        (Some(proof), _) => if proof.head_seq == current.head_seq && proof.revision == current.revision {
            "untrusted"@
        } else {
            "stale"@
        },
    }
}

} // verus!
