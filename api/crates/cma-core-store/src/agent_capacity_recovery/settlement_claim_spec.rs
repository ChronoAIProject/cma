verus! {

pub open spec fn recovery_claim_terminal_rule(phase: ResultPhase, terminal: bool) -> bool {
    terminal == !(phase is Admitted || phase is Attaching)
}

}
