verus! {

pub open spec fn stop_reason_rule(reason: AgentStopReason, label: &str) -> bool {
    &&& (reason is Owner <==> label@ == "owner"@)
    &&& (reason is Operator <==> label@ == "operator"@)
    &&& (reason is RuntimeLost <==> label@ == "runtime_lost"@)
    &&& (reason is SandboxRetired <==> label@ == "sandbox_retired"@)
    &&& (reason is BindingRetired <==> label@ == "binding_retired"@)
    &&& (reason is Failed <==> label@ == "failed"@)
}

}
