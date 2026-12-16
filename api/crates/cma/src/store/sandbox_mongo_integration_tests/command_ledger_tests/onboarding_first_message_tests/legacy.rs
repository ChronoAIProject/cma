use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn onboarding_first_message_legacy_replay_preserves_unbound_admission() {
    let (client, name) = database("inline_legacy").await;
    let db = client.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&db).await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let sandbox = active_sandbox("sbx_legacy");
    let workspace = ready_workspace(&sandbox, "ws_legacy", "project");
    store.create_sandbox(sandbox).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();

    let actor = ResourceActor::Human {
        subject: workspace.owner.clone(),
    };
    let mut legacy = request(&workspace, "legacy", Some(actor.clone()));
    let created = store.admit_agent(legacy.clone()).await.unwrap();
    let agent_id = &created.creation().agent.id;
    // Model the persisted shape of an admission made by a legacy writer.
    let sidecar = crate::store::trigger_first_messages::FIELD;
    assert_eq!(
        store
            .agents
            .update_one(
                doc! { "_id": agent_id.as_str() },
                doc! { "$unset": { sidecar: "" } },
            )
            .await
            .unwrap()
            .modified_count,
        1,
    );
    assert_eq!(
        crate::store::trigger_first_messages::collection(&store)
            .delete_one(doc! { "agent_id": agent_id.as_str() })
            .await
            .unwrap()
            .deleted_count,
        1,
    );
    assert_eq!(
        store
            .agent_commands
            .delete_many(doc! {})
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let old = store.get_agent(agent_id).await.unwrap().unwrap();
    assert!(old
        .conversation
        .first_message
        .as_ref()
        .unwrap()
        .common_binding
        .is_none());

    legacy.agent_id = AgentId::generate();
    legacy.worktree_id = WorktreeId::generate();
    // A numbered admission with its command removed is corrupt, not legacy.
    assert!(matches!(
        store.admit_agent(legacy.clone()).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store
        .agents
        .update_one(
            doc! {"_id": agent_id.as_str()},
            doc! {"$unset": {
                "startup_command": "", "startup_command_hold": "",
                "startup_first_input": "", "startup_command_origin": "",
                "admission_first_input": "", "op_lease": "",
            }},
        )
        .await
        .unwrap();
    let old = store.get_agent(agent_id).await.unwrap().unwrap();
    let replay = store.admit_agent(legacy).await.unwrap();
    assert!(matches!(replay, AgentAdmissionResult::Existing(_)));
    assert_eq!(replay.creation().agent, old);

    for actor in [
        None,
        Some(ResourceActor::Human {
            subject: SubjectId::new("different-owner"),
        }),
    ] {
        assert!(matches!(
            store
                .admit_agent(request(&workspace, "untrusted", actor))
                .await,
            Err(SandboxStoreError::FirstMessageAttributionInvalid)
        ));
    }

    let mut no_message = request(&workspace, "no-message", Some(actor));
    no_message.first_message = None;
    assert!(store
        .admit_agent(no_message)
        .await
        .unwrap()
        .creation()
        .agent
        .conversation
        .first_message
        .is_none());
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        0
    );
    assert_eq!(
        crate::store::trigger_first_messages::collection(&store)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn onboarding_first_message_binding_refusal_rolls_back_agent_and_command() {
    let (client, name) = database("inline_binding_rollback").await;
    let db = client.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&db).await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = active_sandbox("sbx_binding_rollback");
    let workspace = ready_workspace(&parent, "ws_binding_rollback", "project");
    store.create_sandbox(parent).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let req = request(
        &workspace,
        "binding-rollback",
        Some(ResourceActor::Human {
            subject: workspace.owner.clone(),
        }),
    );
    let binding_collection = "trigger_first_message_bindings";
    // Reject the binding insert after command reservation inside one transaction.
    db.run_command(doc! {"collMod": binding_collection,
    "validator": {"rejected_fixture_field": {"$exists": true}},
    "validationAction":"error"})
        .await
        .unwrap();
    assert!(store.admit_agent(req.clone()).await.is_err());
    for collection in ["agents", "worktrees", "agent_commands", binding_collection] {
        assert_eq!(
            db.collection::<mongodb::bson::Document>(collection)
                .count_documents(doc! {})
                .await
                .unwrap(),
            0,
            "{collection}"
        );
    }
    db.run_command(doc! {"collMod":binding_collection,"validator":{}})
        .await
        .unwrap();
    let admitted = store.admit_agent(req.clone()).await.unwrap();
    assert_eq!(
        store.admit_agent(req).await.unwrap().creation(),
        admitted.creation()
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    db.drop().await.unwrap();
}

fn request(workspace: &Workspace, key: &str, actor: Option<ResourceActor>) -> AgentAdmission {
    let mut request = agent_admission(workspace, "", key);
    request.origin = AgentOrigin::Lifecycle {
        operation_id: key.into(),
    };
    request.creation_key = format!(
        "lifecycle:{}",
        layer2_core::profiles::content_digest(&request.origin).unwrap()
    );
    request.created_by = actor;
    request.event_at = layer2_core::now_rfc3339();
    let mut first = FirstMessageRecord::new(
        request.creation_key.clone(),
        "Inspect the project.",
        request.event_at.clone(),
    )
    .unwrap();
    first.purpose = Some(FirstMessagePurpose::Task);
    request.first_message = Some(first);
    request
}
