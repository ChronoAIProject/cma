verus! {

pub open spec fn same_inventory_owner(expected: InventoryOwner<'_>, observed: InventoryOwner<'_>) -> bool {
    match (expected, observed) {
        (InventoryOwner::Person(expected), InventoryOwner::Person(observed)) => expected@ == observed@,
        (InventoryOwner::Organization(expected), InventoryOwner::Organization(observed)) => expected@ == observed@,
        _ => false,
    }
}

pub open spec fn removal_result_rule(
    status: Option<u16>,
    expected: InventoryOwner<'_>,
    id: &str,
    observation: Option<RemovalInventory<'_>>,
    result: RemovalDecision,
) -> bool {
    let applied = status.is_some() && 200 <= status.unwrap() <= 299;
    let confirmable = status.is_none() || status == Some(404u16);
    let absent = match observation {
        None => false,
        Some(inventory) => same_inventory_owner(expected, inventory.owner)
            && super::provider_inventory::complete_inventory_rule(inventory.total, inventory.ids@, true)
            && !(exists |index: int| 0 <= index < inventory.ids@.len()
                && (#[trigger] inventory.ids@[index])@ == id@),
    };
    &&& (result is Complete) == (applied || (confirmable && absent))
    &&& (result is Pending) == (confirmable && !absent)
    &&& (result is Unanswered) == (!applied && !confirmable)
}

}
