verus! {

pub open spec fn event_phase_emitted_rule(phase: &str, completed: bool, emit: bool) -> bool {
    !emit <==> !completed && phase@ != "total"@
}

pub open spec fn event_phase_reason_rule(outcome: &str, reason: &str, label: &str) -> bool {
    &&& outcome@ == "started"@ ==> label@ == "none"@
    &&& outcome@ != "started"@ ==> label@ == reason@
}


pub open spec fn event_diagnostic_completion_rule(
    observed: EventDiagnostic,
    out: (&str, &str),
) -> bool {
    if observed is Complete {
        out.0@ == "completed"@ && out.1@ == "none"@
    } else {
        out.0@ == "error"@
            && match observed {
                EventDiagnostic::Complete => false,
                EventDiagnostic::NotFound => out.1@ == "not_found"@,
                EventDiagnostic::StoreUnavailable => out.1@ == "store_unavailable"@,
                EventDiagnostic::LedgerRefused => out.1@ == "ledger_refusal"@,
                EventDiagnostic::Access(reason) => out.1@ == reason@,
                EventDiagnostic::AuthorityUnavailable => out.1@ == "authority_unavailable"@,
                EventDiagnostic::AuthorityRefused => out.1@ == "authority_refusal"@,
                EventDiagnostic::InvalidInput => out.1@ == "invalid_input"@,
                EventDiagnostic::ModelMismatch => out.1@ == "model_mismatch"@,
            }
    }
}

}
