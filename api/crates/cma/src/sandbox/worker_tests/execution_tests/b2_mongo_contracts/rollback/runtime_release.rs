use super::*;

pub(in crate::sandbox::worker_tests::execution_tests::b2_mongo_contracts) async fn initial_runtime_release_preserves_admitted_agent_digest_after_release_advances(
) {
    use crate::store::{CreateResult, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore};
    use layer2_core::profiles::private_sandbox_profile_id;
    use layer2_core::sandbox::SandboxRuntimeImageOrigin;

    let (mut store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let image = |digest: char| {
        format!(
            "registry.example/runtime@sha256:{}",
            digest.to_string().repeat(64)
        )
    };
    let admitted_image = image('a');
    let current_image = image('b');
    store.runtime_image_origin_enabled = true;
    store = store.with_managed_runtime_version(admitted_image.clone());
    let mut sandbox = harness.create().await;
    let key = "fixture-release-admission";
    let operations = MongoAgentLifecycleStore::open(&database).await.unwrap();
    let input = LifecycleInput {
        behavior: LifecycleBehavior::PromptRepository,
        request: serde_json::from_value(serde_json::json!({
            "name": "Fixture Desktop", "desktop": true, "initial_message": "fixture task"
        }))
        .unwrap(),
        resolved_image: Some(admitted_image.clone()),
        capacity: None,
        managed_agent_instructions: None,
        setup_message: None,
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    };
    let CreateResult::Created(operation_id) =
        operations.create(&sandbox.owner, key, input).await.unwrap()
    else {
        panic!("expected a new Desktop lifecycle operation");
    };
    let operation = operations.claim(&operation_id).await.unwrap().unwrap();
    let lease = operation.lease().unwrap();
    sandbox.origin = SandboxOrigin::Lifecycle { operation_id };
    sandbox.profile.id =
        private_sandbox_profile_id(&sandbox.owner, &format!("agent-manager:{key}:sandbox"))
            .unwrap();
    sandbox.profile.content.runtime_image = Some(admitted_image.clone());
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    let at = layer2_core::now_rfc3339();
    let id = sandbox.id.clone();
    let name = SandboxAdmissionName::Allocate(sandbox.name.clone());
    let request = SandboxAdmission::new(sandbox, name, 1, at)
        .unwrap()
        .with_lifecycle_lease(&lease.token);
    store.admit_sandbox(request).await.unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    assert_eq!(
        parent.lifecycle.runtime_image_origin,
        Some(SandboxRuntimeImageOrigin::ManagedDesktop)
    );
    let original =
        harness.worker_with_runtime_image("original", harness.adapter.clone(), &admitted_image);
    let successor =
        harness.worker_with_runtime_image("successor", harness.adapter.clone(), &current_image);
    for worker in [original, successor] {
        let request = worker.cold_provision_request(&ctx, &parent).await.unwrap();
        assert_eq!(request.generation, ctx.runtime_generation);
        assert_eq!(
            request.spec.runtime_image.as_deref(),
            Some(admitted_image.as_str())
        );
        assert_eq!(request.released.unwrap().agent, admitted_image);
    }
    database.drop().await.unwrap();
}
