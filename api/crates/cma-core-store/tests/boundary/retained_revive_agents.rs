use cma_core_store::retained_revive_agents::{
    paused_agent_query,
    rules::{
        paused_agent_lineage_matches, revive_agent_query_limit, revive_agent_slot_available,
        PausedAgentLineage,
    },
};
use mongodb::bson::doc;

#[test]
fn paused_revive_agent_boundary_keeps_limit_and_lineage() {
    assert_eq!(
        paused_agent_query("retained"),
        (
            doc! {"sandbox_id": "retained", "status": "paused"},
            doc! {"_id": 1},
            257,
        )
    );
    assert_eq!(revive_agent_query_limit(0), 1);
    assert_eq!(revive_agent_query_limit(u32::MAX), 4_294_967_296);
    assert!(revive_agent_slot_available(255, 256));
    assert!(!revive_agent_slot_available(256, 256));
    assert!(!revive_agent_slot_available(0, 0));
    for (sandbox, owner, status, accepted) in [
        ("retained", "owner", "paused", true),
        ("other", "owner", "paused", false),
        ("retained", "other", "paused", false),
        ("retained", "owner", "ready", false),
        ("retained", "owner", "Paused", false),
    ] {
        let agent = PausedAgentLineage {
            sandbox_id: sandbox,
            owner,
            status,
        };
        assert_eq!(
            paused_agent_lineage_matches(&agent, "retained", "owner"),
            accepted,
        );
    }
}
