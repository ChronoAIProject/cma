use cma_operation_runner::ownership::{
    legacy_cancelled_successor, legacy_unconfirmed_may_forget, OwnerIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_legacy_cancelled_successor() {
    let newer = legacy_cancelled_successor(7, Some(8));
    assert(newer == Some(8)); // checks legacy_cancelled_successor_result with check_legacy_cancelled_successor in ownership::legacy_retirement_readbacks_keep_their_distinct_rules
    let equal = legacy_cancelled_successor(7, Some(7));
    let absent = legacy_cancelled_successor(7, None);
    assert(equal is None && absent is None);
}

pub fn check_legacy_unconfirmed_may_forget() {
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "peer", epoch: 7, protocol: 1 };
    let same = legacy_unconfirmed_may_forget(owner, Some(owner));
    assert(!same); // checks legacy_unconfirmed_may_forget_result with check_legacy_unconfirmed_may_forget in ownership::legacy_retirement_readbacks_keep_their_distinct_rules
    let successor = OwnerIdentity { epoch: 8, ..owner };
    let changed = legacy_unconfirmed_may_forget(owner, Some(successor));
    let absent = legacy_unconfirmed_may_forget(owner, None);
    assert(changed && absent);
}

}
