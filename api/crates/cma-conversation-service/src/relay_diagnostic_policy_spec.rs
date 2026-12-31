verus! {

pub open spec fn relay_recovery_outcome_rule(status: Option<u16>, outcome: &str) -> bool {
    &&& (outcome@ == "started"@ <==> status is None)
    &&& (outcome@ == "recovered"@ <==> (status matches Some(code) && 200 <= code < 300))
    &&& (outcome@ == "refused"@ <==> (status matches Some(code) && (code < 200 || 300 <= code)))
}


pub open spec fn relay_diagnostic_target_rule<T>(
    surface: &DiagnosticSurface<T>, status: u16, target: &Option<DiagnosticSurface<T>>,
) -> bool {
    let unavailable_only = surface is PeerControl || surface is Settings || surface is Skills;
    match target {
        None => unavailable_only && status != 503,
        Some(selected) => selected == surface && (!unavailable_only || status == 503),
    }
}

}
