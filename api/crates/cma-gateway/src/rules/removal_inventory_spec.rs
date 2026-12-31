verus! {

pub open spec fn same_inventory_owner(expected: InventoryOwner<'_>, observed: InventoryOwner<'_>) -> bool {
    match (expected, observed) {
        (InventoryOwner::Person(expected), InventoryOwner::Person(observed)) => expected@ == observed@,
        (InventoryOwner::Organization(expected), InventoryOwner::Organization(observed)) => expected@ == observed@,
        _ => false,
    }
}

pub open spec fn inventory_request_rule(
    endpoint: InventoryEndpoint,
    expected: InventoryOwner<'_>,
    credential_subject: &str,
    result: InventoryRequest<'_>,
) -> bool {
    let path = match endpoint {
        InventoryEndpoint::Keys => "/api/v1/api-keys"@,
        InventoryEndpoint::Routes => "/api/v1/channel-conversations"@,
    };
    &&& result.path@ == path
    &&& match expected {
        InventoryOwner::Person(_) => result.organization.is_none()
            && same_inventory_owner(InventoryOwner::Person(credential_subject), result.owner),
        InventoryOwner::Organization(subject) => (match result.organization {
            Some(observed) => observed@ == subject@,
            None => false,
        })
            && same_inventory_owner(expected, result.owner),
    }
}

pub open spec fn inventory_scope_rule(
    owner: InventoryOwner<'_>,
    first: Option<(&str, &str)>,
    extra: bool,
    matches: bool,
) -> bool {
    matches == (!extra && match owner {
        InventoryOwner::Person(_) => first.is_none(),
        InventoryOwner::Organization(expected) => match first {
            None => false,
            Some((name, subject)) => name@ == "org_id"@ && subject@ == expected@,
        },
    })
}

pub open spec fn inventory_response_rule(requested: &str, received: &str, matches: bool) -> bool {
    matches == (requested@ == received@)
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

pub open spec fn route_removal_set_rule(
    target: RemovalDecision,
    routes: Seq<Route>,
    bot: &str,
    remaining_keys: Option<&[String]>,
    complete: bool,
) -> bool {
    complete == ((target is Complete) && match remaining_keys {
        None => true,
        Some(keys) => {
            &&& forall |i: int| 0 <= i < routes.len()
                && super::provider_observation::route_uses_held_key(#[trigger] routes[i], keys@)
                ==> super::provider_observation::observed_route_rule(&routes[i], bot, keys@, true)
            &&& super::provider_observation::held_route_indices(routes, keys@, routes.len()).len() == 0
        },
    })
}

}
