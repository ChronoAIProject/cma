verus! {

pub open spec fn final_delete_rule(numbered: bool, current: AgentStatus, next: AgentStatus, ends: bool) -> bool {
    ends <==> numbered && current is Deleting && next is Deleted
}

pub open spec fn sandbox_proof_rule(stops: bool, deletes: bool, same_receipts: bool, needed: bool) -> bool {
    needed <==> same_receipts && (stops || deletes)
}

pub open spec fn missing_runtime_rule(stop: &AbsentRuntime, refused: bool) -> bool {
    if stop.process_absent || stop.accepted {
        !refused
    } else {
        refused <==> stop.stops && stop.runtime_missing
    }
}

}
