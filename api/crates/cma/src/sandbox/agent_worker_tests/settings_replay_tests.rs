use super::first_message_contention_tests::scoped_startup::Fixture;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::AgentSettings;
use layer2_core::{Authorization, Caller, Capability};
use mongodb::bson::{doc, Document};
use mongodb::Client;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn settings_survive_reattachment_with_original_profile_and_open_receipt() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let admitted = harness.admit("settings-replay", Vec::new()).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": ready.id.as_str()};
    let initial_record = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let attachment = initial_record
        .get_document("startup_ready_receipt")
        .expect("Ready preserves the original Open evidence");
    let settings = AgentSettings {
        model: "gpt-6".into(),
        reasoning_effort: ThinkingEffort::XHigh,
        permission_mode: layer2_core::profiles::PermissionLevel::Guarded,
        system_prompt: None,
    };
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    operations
        .update_settings(&caller, &ready.id, settings.clone())
        .await
        .unwrap();
    let target = Harness::target(&ready);
    assert!(harness.registry.resolve(&target).is_some());
    let authority = fixture.authority(&ready).await;
    harness.registry.detach_owner(&authority.token);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.reconcile_connections().await, 1);
    let recovered = harness.stored(&ready.id).await;
    assert!(recovered.operation_lease().is_none());
    assert_eq!(recovered.status, AgentStatus::Ready);
    assert_eq!(recovered.settings(), settings);
    assert_eq!(recovered.profile, ready.profile);
    assert_eq!(
        recovered.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        recovered.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    let recovered_record = agents.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        recovered_record
            .get_document("startup_ready_receipt")
            .unwrap(),
        attachment
    );
    assert!(harness.registry.resolve(&target).is_some());
    fixture.database.drop().await.unwrap();
}
