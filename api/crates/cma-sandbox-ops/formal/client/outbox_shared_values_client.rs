use cma_sandbox_ops::outbox_shared_values::*;
use vstd::prelude::*;

verus! {

pub fn check_debt_resource_text_rule(resource: &DebtResource) {
    let (id, tag) = debt_resource_text(resource);
    match resource {
        DebtResource::Sandbox(original) => {
            assert(tag@ == "sandbox"@); // checks debt_resource_text_rule with outbox_shared_values_client::check_debt_resource_text_rule in outbox_shared_values::outbox_shared_values_preserve_builders
            assert(id@ == original.0@);
        }
        DebtResource::Workspace(original) => {
            assert(tag@ == "workspace"@);
            assert(id@ == original.0@);
        }
        DebtResource::Agent(original) => {
            assert(tag@ == "agent"@);
            assert(id@ == original.0@);
        }
    }
}

pub fn check_outbox_settlement_closed_rule(blocked: &SettlementGate, missing: &SettlementGate, open: &SettlementGate, quiet: &SettlementGate)
    requires
        blocked.missing@.len() == 0, blocked.unresolved@.len() == 1,
        missing.missing@.len() == 1, missing.unresolved@.len() == 0,
        open.missing@.len() == 1, open.unresolved@.len() == 1,
        quiet.missing@.len() == 0, quiet.unresolved@.len() == 0,
{
    let remains = outbox_settlement_closed(blocked);
    assert(!remains); // checks outbox_settlement_closed_rule with outbox_shared_values_client::check_outbox_settlement_closed_rule in outbox_shared_values::outbox_settlement_closes_only_when_both_lists_are_empty
    let remains = outbox_settlement_closed(missing);
    assert(!remains);
    let remains = outbox_settlement_closed(open);
    assert(!remains);
    let closed = outbox_settlement_closed(quiet);
    assert(closed);
}

}
