use cma_gateway::removal_inventory::{
    removal_decision, InventoryOwner, RemovalDecision, RemovalInventory,
};
use vstd::prelude::*;

verus! {

pub fn check_removal_decision(ids: &[&str], total: u64, target: &str) {
    let empty = removal_decision(Some(404u16), InventoryOwner::Organization("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Organization("owner"), total: 0, ids: &[],
    }));
    let wrong_owner = removal_decision(Some(404u16), InventoryOwner::Organization("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Organization("different-owner"), total: 0, ids: &[],
    }));
    let wrong_kind = removal_decision(Some(404u16), InventoryOwner::Person("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Organization("owner"), total: 0, ids: &[],
    }));
    let truncated = removal_decision(Some(404u16), InventoryOwner::Person("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Person("owner"), total: 1, ids: &[],
    }));
    let unknown = removal_decision(Some(404u16), InventoryOwner::Person("owner"), "target", None);
    let applied = removal_decision(Some(204u16), InventoryOwner::Person("owner"), "target", None);
    let unavailable = removal_decision(Some(503u16), InventoryOwner::Person("owner"), "target", None);
    assert(empty is Complete && wrong_owner is Pending && wrong_kind is Pending && truncated is Pending && unknown is Pending && applied is Complete && unavailable is Unanswered); // checks removal_result_rule with check_removal_decision in observed_binding::route_custody::removal_inventory_binds_exact_owner_and_target
    let removed = removal_decision(Some(404u16), InventoryOwner::Person("owner"), target, Some(RemovalInventory {
        owner: InventoryOwner::Person("owner"), total, ids,
    }));
    assert(removed is Complete ==> total == ids@.len());
    assert(removed is Complete ==> forall |i: int| 0 <= i < ids@.len() ==> (#[trigger] ids@[i])@ != target@);
}

}
