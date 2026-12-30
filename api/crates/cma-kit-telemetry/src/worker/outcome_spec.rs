verus! {
pub open spec fn phase_success_rule(outcome: &str) -> bool {
    outcome@ =~= "ok"@ || outcome@ =~= "idle"@ || outcome@ =~= "attempted"@
}
}
