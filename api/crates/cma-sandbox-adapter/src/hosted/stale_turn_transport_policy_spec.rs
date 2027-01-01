use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn stale_turn_transport_rule(qualified: bool, native: bool, direct: bool, allowed: bool) -> bool {
    allowed <==> qualified && native && !direct
}

pub open spec fn stale_turn_owner_rule(agent: &str, writer: u64, requested: &str, epoch: u64, exact: bool) -> bool {
    exact <==> (agent@, writer) == (requested@, epoch)
}

pub open spec fn stale_turn_target_rule(runtime: &str, sandbox: Option<&str>, requested: &str, expected_sandbox: &str, exact: bool) -> bool {
    exact <==> runtime@ == requested@ && sandbox is Some && sandbox->Some_0@ == expected_sandbox@
}

pub open spec fn stale_turn_reply_rule(status: u16, route: StaleTurnReplyRoute) -> bool {
    match route {
        StaleTurnReplyRoute::Read => 200 <= status < 300,
        StaleTurnReplyRoute::Unsupported => status == 404 || status == 501,
        StaleTurnReplyRoute::Unconfirmed => !(200 <= status < 300) && status != 404 && status != 501,
    }
}

pub open spec fn stale_turn_unwritten_request_rule(operation: &str, stream: Option<&str>, allowed: bool) -> bool {
    allowed <==> provider_finality_digest_rule(operation.spec_bytes()) && stream is Some
}

pub open spec fn stale_turn_unwritten_receipt_rule(checked_seal: bool, receipt: &str, operation: &str, allowed: bool) -> bool {
    allowed <==> checked_seal && receipt@ == operation@
}

pub open spec fn stale_turn_action_status_rule(stop: bool, status: u16, allowed: bool) -> bool {
    allowed <==> (stop && status == 202) || (!stop && status == 200)
}

pub open spec fn stale_turn_evidence_bound_rule(requested: usize, cap: usize, result: usize) -> bool {
    result <= requested && result <= cap && (result == requested || result == cap)
}

}
