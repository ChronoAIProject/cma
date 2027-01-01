verus! {

pub open spec fn inventory_linkage_rule(parent: &ParentLink<'_>, observed: &AgentRead<'_>, result: InventoryLink) -> bool {
    match observed {
        AgentRead::Missing => result is Missing,
        AgentRead::Quarantined => result is Quarantined,
        AgentRead::Unreadable => result is Unreadable,
        AgentRead::Live(agent) => {
            let identity = agent.agent@ == parent.agent@ && agent.owner@ == parent.owner@;
            let active = agent.turn is Some;
            let same_turn = agent.turn == parent.turn;
            let generations = agent.generation is Some && parent.generation is Some;
            match result {
                InventoryLink::IdentityConflict => !identity,
                InventoryLink::NoActiveTurn => identity && !active,
                InventoryLink::DifferentActiveTurn => identity && active && !same_turn,
                InventoryLink::GenerationMissing => identity && active && same_turn && !generations,
                InventoryLink::GenerationChanged => identity && active && same_turn && generations
                    && agent.generation != parent.generation,
                InventoryLink::MatchingActiveTurn => identity && active && same_turn && generations
                    && agent.generation == parent.generation,
                _ => false,
            }
        },
    }
}

pub open spec fn linkage_tag(result: &InventoryLink) -> Seq<char> {
    match result {
        InventoryLink::Missing => "agent_missing"@,
        InventoryLink::Quarantined => "agent_quarantined"@,
        InventoryLink::Unreadable => "agent_unreadable"@,
        InventoryLink::IdentityConflict => "agent_identity_conflict"@,
        InventoryLink::NoActiveTurn => "no_active_turn"@,
        InventoryLink::DifferentActiveTurn => "different_active_turn"@,
        InventoryLink::GenerationMissing => "generation_missing"@,
        InventoryLink::GenerationChanged => "generation_changed"@,
        InventoryLink::MatchingActiveTurn => "matching_active_turn"@,
    }
}

pub open spec fn projects_agent(result: &InventoryLink) -> bool {
    result is NoActiveTurn || result is DifferentActiveTurn || result is GenerationMissing
        || result is GenerationChanged || result is MatchingActiveTurn
}

pub open spec fn inventory_linkage_tag_rule(result: &InventoryLink, tag: &str) -> bool {
    tag@ == linkage_tag(result)
}

pub open spec fn inventory_linkage_observation_rule(result: &InventoryLink, visible: bool) -> bool {
    visible <==> projects_agent(result)
}

}
