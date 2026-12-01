use super::first_message_contention_tests::scoped_startup::Fixture;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::AgentSettings;
use layer2_core::{Authorization, Caller, Capability};
use mongodb::bson::{doc, Document};

pub(super) async fn exercise() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("C3 MongoDB replica set fixture is required");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let admitted = harness.admit("settings-replay", Vec::new()).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let agents = fixture.database.collection::<Document>("agents");
    let id = doc! {"_id": ready.id.as_str()};
    let ready_row = agents.find_one(id.clone()).await.unwrap().unwrap();
    let open_receipt = ready_row.get_document("startup_ready_receipt").unwrap();
    let target = Harness::target(&ready);
    assert!(harness.registry.resolve(&target).is_some());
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
    let authority = fixture.authority(&ready).await;
    harness.registry.detach_owner(&authority.token);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.reconcile_connections().await, 1);
    let recovered = harness.stored(&ready.id).await;
    assert_eq!(recovered.status, AgentStatus::Ready);
    assert_eq!(recovered.settings(), settings);
    assert_eq!(recovered.profile, ready.profile);
    assert_eq!(recovered.work.receipts, ready.work.receipts);
    let recovered_row = agents.find_one(id).await.unwrap().unwrap();
    assert_eq!(
        recovered_row.get_document("startup_ready_receipt").unwrap(),
        open_receipt
    );
    assert_eq!(
        recovered.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        recovered.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    assert!(harness.registry.resolve(&target).is_some());
    fixture.database.drop().await.unwrap();
}
