use cma_usage::inventory_linkage::{
    inventory_linkage, AgentLink, AgentRead, InventoryLink, ParentLink,
};
use vstd::prelude::*;

verus! {

pub fn check_linkage_precedence() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("foreign");
    }
    let parent = ParentLink { agent: "agent", owner: "owner", turn: Some(2), generation: Some(3) };
    let inactive = AgentRead::Live(AgentLink {
        agent: "agent", owner: "owner", turn: None, generation: None,
    });
    let outcome = inventory_linkage(&parent, &inactive);
    assert(outcome is NoActiveTurn); // checks inventory_linkage_rule as inventory_linkage with inventory_linkage_client::check_linkage_precedence in inventory_linkage::tests::retained_inventory_linkage_precedence

    let foreign = AgentRead::Live(AgentLink {
        agent: "agent", owner: "foreign", turn: None, generation: None,
    });
    let outcome = inventory_linkage(&parent, &foreign);
    assert(outcome is IdentityConflict);

    let different = AgentRead::Live(AgentLink {
        agent: "agent", owner: "owner", turn: Some(1), generation: None,
    });
    let outcome = inventory_linkage(&parent, &different);
    assert(outcome is DifferentActiveTurn);

    let missing_generation = AgentRead::Live(AgentLink {
        agent: "agent", owner: "owner", turn: Some(2), generation: None,
    });
    let outcome = inventory_linkage(&parent, &missing_generation);
    assert(outcome is GenerationMissing);

    let changed_generation = AgentRead::Live(AgentLink {
        agent: "agent", owner: "owner", turn: Some(2), generation: Some(4),
    });
    let outcome = inventory_linkage(&parent, &changed_generation);
    assert(outcome is GenerationChanged);

    let same = AgentRead::Live(AgentLink {
        agent: "agent", owner: "owner", turn: Some(2), generation: Some(3),
    });
    let outcome = inventory_linkage(&parent, &same);
    assert(outcome is MatchingActiveTurn);
    let outcome = inventory_linkage(&parent, &AgentRead::Quarantined);
    assert(outcome is Quarantined);
    let outcome = inventory_linkage(&parent, &AgentRead::Unreadable);
    assert(outcome is Unreadable);
    let outcome = inventory_linkage(&parent, &AgentRead::Missing);
    assert(outcome is Missing);
}

pub fn check_linkage_tag() {
    let exact = InventoryLink::MatchingActiveTurn.tag();
    assert(exact@ == "matching_active_turn"@); // checks inventory_linkage_tag_rule as inventory_linkage_tag with inventory_linkage_client::check_linkage_tag in inventory_linkage::tests::retained_inventory_linkage_precedence
    let refused = InventoryLink::GenerationChanged.tag();
    assert(refused@ == "generation_changed"@);
}

pub fn check_linkage_observation() {
    let visible = InventoryLink::DifferentActiveTurn.includes_observation();
    assert(visible);
    let hidden = InventoryLink::IdentityConflict.includes_observation();
    assert(!hidden); // checks inventory_linkage_observation_rule as inventory_linkage_observation with inventory_linkage_client::check_linkage_observation in inventory_linkage::tests::retained_inventory_linkage_precedence
}

}
