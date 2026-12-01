use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn onboarding_first_message_http_rejects_missing_authority_and_empty_desktop() {
    use layer1_public::rest::{AgentLifecycleProvisioner, AgentLifecycleProvisioningError};
    let (client, name) = database("inline_onboarding_refusals").await;
    let db = client.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&db).await;
    let harness = LifecycleHarness::open(&db, None).await;
    let empty_desktop = json!({"name":"Empty desktop", "desktop":true});
    call(
        &harness.app,
        Method::POST,
        "/api/v1/agents",
        Some(&empty_desktop),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let context = owner_context(SubjectId::new("owner"));
    let mut mismatched = context.clone();
    mismatched.actor = ResourceActor::Human {
        subject: SubjectId::new("someone-else"),
    };
    let body = json!({"name":"Inspect source", "initial_message":FIRST_TASK});
    for supplied in [None, Some(&mismatched)] {
        let result = harness
            .lifecycle
            .create(
                &context.caller,
                supplied,
                None,
                serde_json::from_value(body.clone()).unwrap(),
                CREATION_KEY,
            )
            .await;
        assert!(matches!(
            result,
            Err(AgentLifecycleProvisioningError::Forbidden)
        ));
    }
    assert_eq!(
        db.collection::<mongodb::bson::Document>("agent_lifecycle_operations")
            .count_documents(doc! {})
            .await
            .unwrap(),
        0,
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn old_lifecycle_input_without_attribution_settles_as_failed() {
    let (client, name) = database("inline_onboarding_missing_actor").await;
    let db = client.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&db).await;
    let harness = LifecycleHarness::open(&db, Some("false")).await;
    let slots = harness.lifecycle.hold_worker_slots().await;
    let id = harness
        .accept(&json!({"name":"Inspect source", "initial_message":FIRST_TASK}))
        .await;
    let operations = db.collection::<mongodb::bson::Document>("agent_lifecycle_operations");
    assert_eq!(
        operations
            .update_one(doc! {"_id": &id}, doc! {"$unset": {"input.actor": ""}})
            .await
            .unwrap()
            .modified_count,
        1
    );
    tokio::time::timeout(
        Duration::from_secs(10),
        harness.lifecycle.recover_lifecycle_for_test(&id),
    )
    .await
    .unwrap();
    let record = harness
        .operations
        .read_for_owner(&SubjectId::new("owner"), &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.status, "failed");
    assert_eq!(record.attempts, 1);
    assert!(record.agent_id.is_none());
    assert!(harness.operations.claim(&id).await.unwrap().is_none());
    for name in [
        "agents",
        "worktrees",
        "agent_commands",
        "trigger_first_message_bindings",
    ] {
        assert_eq!(
            db.collection::<mongodb::bson::Document>(name)
                .count_documents(doc! {})
                .await
                .unwrap(),
            0,
            "{name}"
        );
    }
    drop(slots);
    db.drop().await.unwrap();
}
