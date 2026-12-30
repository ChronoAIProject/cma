use cma_core_store::retained_revive_agents::{
    paused_agent_query, retained_agent_overflow_query, retained_agent_page_complete,
    retained_agent_page_order,
    rules::{
        paused_agent_lineage_matches, revive_agent_query_limit, revive_agent_slot_available,
        PausedAgentLineage,
    },
};
use layer2_core::sandbox::store::SandboxStoreError;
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

#[test]
fn retained_agent_page_validates_ids_before_probing_overflow() {
    assert_eq!(retained_agent_page_order(), (doc! {"_id": 1}, 256));
    let filter = doc! {"sandbox_id": "retained", "status": "paused"};
    let valid = doc! {"_id": "agent-a"};
    let malformed = doc! {"_id": 1};
    assert!(
        retained_agent_overflow_query(std::slice::from_ref(&valid), filter.clone())
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        retained_agent_overflow_query(std::slice::from_ref(&malformed), filter.clone()),
        Err(SandboxStoreError::Corrupt(_)),
    ));

    let ids: Vec<_> = (0..256).map(|index| format!("agent-{index:03}")).collect();
    let page: Vec<_> = ids.iter().map(|id| doc! {"_id": id.as_str()}).collect();
    assert_eq!(
        retained_agent_overflow_query(&page, filter.clone()).unwrap(),
        Some((
            doc! {"$and": [filter, doc! {"_id": {"$nin": ids}}]},
            doc! {"_id": 1},
        )),
    );
    assert!(retained_agent_page_complete(None).unwrap());
    assert!(!retained_agent_page_complete(Some(&valid)).unwrap());
    assert!(matches!(
        retained_agent_page_complete(Some(&malformed)),
        Err(SandboxStoreError::Corrupt(_)),
    ));
}
