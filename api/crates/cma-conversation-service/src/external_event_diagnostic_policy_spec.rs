verus! {

pub open spec fn event_phase_emitted_rule(phase: &str, completed: bool, emit: bool) -> bool {
    !emit <==> !completed && phase@ != "total"@
}

pub open spec fn event_phase_reason_rule(outcome: &str, reason: &str, label: &str) -> bool {
    &&& outcome@ == "started"@ ==> label@ == "none"@
    &&& outcome@ != "started"@ ==> label@ == reason@
}

}
