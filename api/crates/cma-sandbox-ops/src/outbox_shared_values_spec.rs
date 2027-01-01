verus! {

pub open spec fn debt_resource_text_rule(resource: &DebtResource, result: (&str, &str)) -> bool {
    match resource {
        DebtResource::Sandbox(id) => result.0@ == id.0@ && result.1@ == "sandbox"@,
        DebtResource::Workspace(id) => result.0@ == id.0@ && result.1@ == "workspace"@,
        DebtResource::Agent(id) => result.0@ == id.0@ && result.1@ == "agent"@,
    }
}

pub open spec fn outbox_settlement_closed_rule(gate: &SettlementGate, closed: bool) -> bool {
    closed <==> gate.missing@.len() == 0 && gate.unresolved@.len() == 0
}

}
