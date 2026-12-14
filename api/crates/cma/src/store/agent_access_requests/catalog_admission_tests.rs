use layer2_core::sandbox::agent_access_catalog::{
    CatalogBinding, RequestableCatalog, RequestableService,
};
use layer2_core::sandbox::store::{AgentProvenanceStore, SandboxStore};

use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn requestable_catalog_replay_and_skip_keep_scope_unchanged() {
    let (client, database, store, state) =
        crate::store::agent_access_tools::tests::persisted().await;
    let creation = state.creation.unwrap();
    crate::store::agent_access_tools::tests::publish(&store, &creation.agent_id).await;
    let snapshot = store
        .agent_provenance_snapshot(&creation.agent_id)
        .await
        .unwrap();
    let sandbox = snapshot.resource.lineage.sandbox;
    let requester = AgentAccessRequester {
        agent_id: creation.agent_id.clone(),
        owner: sandbox.owner.clone(),
        sandbox_id: sandbox.id.clone(),
        conversation: "original-native".into(),
        runtime: sandbox.runtime.clone().unwrap(),
        creation,
    };
    let service = ServiceId::new("formalization");
    let proposal = AgentAccessProposal {
        request_key: "formalization-request".into(),
        retry_of: None,
        services: vec![service.to_string()],
        reason: "Submit the reviewed inventory".into(),
    };
    let effective = store
        .agent_access_effective_services(&requester)
        .await
        .unwrap();
    let catalog = RequestableCatalog::new(vec![RequestableService {
        catalog_id: "catalog-formalization".into(),
        slug: service.to_string(),
        name: "Formalization".into(),
        approval_fingerprint: "a".repeat(64),
    }])
    .unwrap();
    let bindings = catalog
        .bind_missing(&[service.clone()], &effective)
        .unwrap();
    assert_eq!(
        bindings,
        [CatalogBinding {
            slug: service.clone(),
            catalog_id: "catalog-formalization".into(),
            approval_fingerprint: "a".repeat(64),
        }]
    );
    let pending = store
        .request_agent_access_with_catalog(
            requester.clone(),
            proposal.clone(),
            Some(CatalogAdmission {
                effective: effective.clone(),
                bindings: bindings.clone(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(pending.phase, AgentAccessPhase::Pending);
    assert_eq!(pending.catalog_bindings, Some(bindings));
    assert_eq!(
        store
            .agent_access_proposal_replay(&requester, &proposal)
            .await
            .unwrap()
            .unwrap()
            .id,
        pending.id,
    );
    let denied = store
        .deny_agent_access(
            &requester.owner,
            &requester.agent_id,
            &pending.id,
            "skip-formalization",
        )
        .await
        .unwrap();
    assert_eq!(denied.phase, AgentAccessPhase::Denied);
    let replay = store
        .agent_access_proposal_replay(&requester, &proposal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (replay.id, replay.phase),
        (pending.id, AgentAccessPhase::Denied)
    );
    let retained = store
        .get_sandbox(&requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.credential.effective_reaches(), effective);
    assert_eq!(
        retained.credential.key_generation,
        sandbox.credential.key_generation
    );
    client.database(&database).drop().await.unwrap();
}
