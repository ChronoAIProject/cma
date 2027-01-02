pub use cma_kit_mongo::guarded::rules::{retired_status_rule, retirement_condition_rule, retirement_fence_rule, retirement_stored_lease_rule};

verus! {

pub open spec fn retirement_closes_rule(facts: RetirementFacts<'_>, closes: bool) -> bool {
    closes <==> {
        &&& facts.entry matches Some(entry) && entry.agent@ == facts.agent@ && entry.sequence == facts.head && entry.event is Deleted
        &&& facts.status is Deleted && !facts.active_turn
        &&& facts.operation matches Some(operation) && operation@.len() > 0
        &&& (facts.stored_status matches Some(status) ==> retired_status_rule(status, false))
    }
}

pub open spec fn retirement_settlement_rule(asked: bool, revision: u64, settlement: RetirementSettlement) -> bool {
    &&& (settlement is Unasked <==> !asked)
    &&& (settlement matches RetirementSettlement::Observed(stored) ==> stored as int == revision)
    &&& (settlement is Overflow <==> asked && revision > i64::MAX)
}

}
