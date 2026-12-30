verus! {

pub open spec fn phase_terminal(phase: AgentAccessPhase, out: bool) -> bool {
    out <==> phase is Succeeded || phase is Denied || phase is Failed
}

pub open spec fn phase_applying(phase: AgentAccessPhase, out: bool) -> bool {
    !out <==> phase is Pending || phase is Connecting || phase_terminal(phase, true)
}

pub open spec fn phase_status(phase: AgentAccessPhase, out: AgentAccessStatus) -> bool {
    &&& (out is Applying <==> phase_applying(phase, true))
    &&& (out is Pending <==> phase is Pending)
    &&& (out is Connecting <==> phase is Connecting)
    &&& (out is Succeeded <==> phase is Succeeded)
    &&& (out is Denied <==> phase is Denied)
    &&& (out is Failed <==> phase is Failed)
}

}
