use cma_gateway::provider_observation::Route;
use cma_gateway::removal_inventory::{
    inventory_request, inventory_response_matches, inventory_scope_matches, removal_decision, route_removal_set_complete,
    InventoryEndpoint, InventoryOwner, RemovalDecision, RemovalInventory,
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
    assert(wrong_owner is Pending && wrong_kind is Pending && truncated is Pending && unknown is Pending && applied is Complete && unavailable is Unanswered);
    let same_scope = removal_decision(None, InventoryOwner::Person("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Person("owner"), total: 0, ids: &[],
    }));
    let other_scope = removal_decision(None, InventoryOwner::Person("owner"), "target", Some(RemovalInventory {
        owner: InventoryOwner::Person("different-owner"), total: 0, ids: &[],
    }));
    assert(other_scope is Pending);
    assert(same_scope is Complete && empty is Complete); // checks removal_result_rule with removal_inventory_cases::check_removal_decision in observed_binding::route_custody::removal_inventory_binds_exact_owner_and_target
    let removed = removal_decision(Some(404u16), InventoryOwner::Person("owner"), target, Some(RemovalInventory {
        owner: InventoryOwner::Person("owner"), total, ids,
    }));
    assert(removed is Complete ==> total == ids@.len());
    assert(removed is Complete ==> forall |i: int| 0 <= i < ids@.len() ==> (#[trigger] ids@[i])@ != target@);
}

pub fn check_inventory_request() {
    let keys = inventory_request(InventoryEndpoint::Keys, InventoryOwner::Person("expected"), "credential");
    let routes = inventory_request(InventoryEndpoint::Routes, InventoryOwner::Organization("organization"), "credential");
    let ghost query_uses_credential = match keys.owner {
        InventoryOwner::Person(subject) => subject@ == "credential"@,
        _ => false,
    };
    let ghost query_uses_organization = match routes.owner {
        InventoryOwner::Organization(subject) => subject@ == "organization"@,
        _ => false,
    };
    let ghost exact_parameter = match routes.organization {
        Some(subject) => subject@ == "organization"@,
        None => false,
    };
    let ghost exact = keys.path@ == "/api/v1/api-keys"@ && keys.organization.is_none()
        && query_uses_credential && routes.path@ == "/api/v1/channel-conversations"@
        && exact_parameter && query_uses_organization;
    assert(exact); // checks inventory_request_rule with removal_inventory_cases::check_inventory_request in observed_binding::route_custody::removal_membership::removal_rejects_a_different_scope_even_when_inventory_is_empty
}

pub fn check_inventory_scope() {
    let personal = inventory_scope_matches(InventoryOwner::Person("actor"), None, false);
    let organization = inventory_scope_matches(InventoryOwner::Organization("owner"), Some(("org_id", "owner")), false);
    let distinct = inventory_scope_matches(InventoryOwner::Organization("owner"), Some(("org_id", "other")), false);
    let wrong_field = inventory_scope_matches(InventoryOwner::Organization("owner"), Some(("owner", "owner")), false);
    let missing = inventory_scope_matches(InventoryOwner::Organization("owner"), None, false);
    let duplicate = inventory_scope_matches(InventoryOwner::Organization("owner"), Some(("org_id", "owner")), true);
    assert(personal && organization && !distinct && !wrong_field && !missing && !duplicate); // checks inventory_scope_rule with removal_inventory_cases::check_inventory_scope in observed_binding::route_custody::removal_membership::removal_rejects_a_different_scope_even_when_inventory_is_empty
}

pub fn check_inventory_response(requested: &str, received: &str) {
    let actual = inventory_response_matches(requested, received);
    let same = inventory_response_matches("https://fixture.invalid/api/v1/api-keys?org_id=org-fixture", "https://fixture.invalid/api/v1/api-keys?org_id=org-fixture");
    let changed = inventory_response_matches("https://fixture.invalid/api/v1/api-keys?org_id=org-fixture", "https://fixture.invalid/api/v1/api-keys?org_id=other-org");
    assert(actual == (requested@ == received@) && same && !changed); // checks inventory_response_rule with removal_inventory_cases::check_inventory_response in observed_binding::route_custody::removal_membership::removal_rejects_a_different_scope_even_when_inventory_is_empty
}

pub fn check_route_removal_set(rows: &[Route], keys: &[String])
    requires rows.len() == 1, keys.len() == 1, rows@[0].agent_api_key_id@ == keys@[0]@,
{
    let remaining = route_removal_set_complete(RemovalDecision::Complete, rows, "bot", Some(keys));
    let empty = route_removal_set_complete(RemovalDecision::Complete, &[], "bot", Some(keys));
    let missing_target = route_removal_set_complete(RemovalDecision::Pending, &[], "bot", Some(keys));
    let single_target = route_removal_set_complete(RemovalDecision::Complete, rows, "bot", None);
    reveal_with_fuel(cma_gateway::provider_observation::held_route_indices, 2);
    assert(!remaining && empty && !missing_target && single_target); // checks route_removal_set_rule with removal_inventory_cases::check_route_removal_set in observed_binding::route_custody::removal_membership::route_cleanup_waits_for_the_complete_selection
}

}
