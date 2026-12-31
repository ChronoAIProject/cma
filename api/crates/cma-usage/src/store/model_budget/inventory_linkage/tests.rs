use super::{inventory_linkage, AgentLink, AgentRead, ParentLink};

#[test]
fn retained_inventory_linkage_precedence() {
    let parent = ParentLink {
        agent: "agent",
        owner: "owner",
        turn: Some(2),
        generation: Some(3),
    };
    for (owner, turn, generation, expected_tag, visible) in [
        ("other", None, None, "agent_identity_conflict", false),
        ("owner", None, None, "no_active_turn", true),
        ("owner", Some(1), None, "different_active_turn", true),
        ("owner", Some(2), None, "generation_missing", true),
        ("owner", Some(2), Some(4), "generation_changed", true),
        ("owner", Some(2), Some(3), "matching_active_turn", true),
    ] {
        let observed = AgentRead::Live(AgentLink {
            agent: "agent",
            owner,
            turn,
            generation,
        });
        let result = inventory_linkage(&parent, &observed);
        assert_eq!(result.tag(), expected_tag);
        assert_eq!(result.includes_observation(), visible);
    }
    for (observed, expected_tag) in [
        (AgentRead::Missing, "agent_missing"),
        (AgentRead::Quarantined, "agent_quarantined"),
        (AgentRead::Unreadable, "agent_unreadable"),
    ] {
        let result = inventory_linkage(&parent, &observed);
        assert_eq!(result.tag(), expected_tag);
        assert!(!result.includes_observation());
    }
}
