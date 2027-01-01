use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::MongoProfileStore;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::profiles::store::SandboxProfileStore;
use layer2_core::profiles::SandboxProfileSnapshot;
use layer2_core::sandbox::store::SandboxLifecycleCommandResult;
use layer2_core::sandbox::SandboxLifecycleCommandDisposition;
use mongodb::bson::{self, doc, Document};

impl SandboxWorker {
    pub(crate) async fn exercise_managed_command_revive(
        source: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    ) -> (Sandbox, Sandbox) {
        let mut fixture = FencedNativeFixture::new().await;
        let image = runtime_image();
        let different_default = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let created = create_with_empty_bootstrap_roster(&fixture).await;
        let bootstrap = fixture
            .context(&created.id)
            .await
            .keys()
            .bootstrap_workspace_id(0);
        let active = fixture
            .drive(&created.id, SandboxStatus::Active, &image)
            .await;
        let published_workspace = fixture
            .store
            .get_workspace(&bootstrap)
            .await
            .unwrap()
            .unwrap();
        let pinned = &active.profile.content.workspace_profiles[0];
        assert_eq!(published_workspace.profile.id, pinned.id);
        assert_eq!(published_workspace.profile.revision, pinned.revision);
        assert!(published_workspace
            .profile
            .content
            .agent_profiles
            .is_empty());
        let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
        let store = fixture.store.as_ref().clone().with_released_runtime(source);
        let command = store.prepare_shared_revive_command(&agent, &active).await;
        let command_id = &command.receipt.envelope.command_id;

        let pause = store.admit_updated_sandbox_pause_fixture(&active).await;
        let paused = fixture
            .drive(&active.id, SandboxStatus::Paused, &image)
            .await;
        let pause_lease = paused.operation_lease().unwrap();
        assert_eq!(pause_lease.op_id, pause.lease.op_id);
        assert_eq!(pause_lease.op_fence, pause.lease.op_fence);
        assert!(paused.supports_retained_runtime_update());
        assert_eq!(paused.retained_runtime_binding(), active.runtime.as_ref());
        assert_eq!(paused.lifecycle.home, active.lifecycle.home);
        let parked = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        let parked_lease = parked.operation_lease().unwrap();
        assert_eq!(parked_lease.op_id, pause_lease.op_id);
        assert_eq!(parked_lease.op_kind, MajorOpKind::PauseSandbox);
        assert_eq!(parked_lease.op_fence, agent.operation_fence() + 1);
        assert_eq!(
            parked.conversation.conversation_id,
            agent.conversation.conversation_id
        );

        let SandboxLifecycleCommandResult::Accepted(outcome) =
            store.schedule_shared_revive_command(&command).await
        else {
            panic!("managed command revival must be admitted");
        };
        assert_eq!(
            outcome.disposition,
            SandboxLifecycleCommandDisposition::Scheduled
        );
        let reviving = fixture.stored(&active.id).await;
        assert_eq!(reviving, outcome.sandbox);
        assert_eq!(reviving.status, SandboxStatus::Reviving);
        let operation = fixture.context(&active.id).await;
        let retained = paused.retained_runtime_binding().unwrap();
        assert_eq!(operation.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(operation.lease.op_fence, pause.lease.op_fence + 1);
        assert_eq!(
            operation.runtime_generation,
            paused.lifecycle.runtime_generation_high_water + 1
        );
        let parents = fixture.database().collection::<Document>("sandboxes");
        let parent_filter = doc! {"_id": active.id.as_str()};
        let parent = parents
            .find_one(parent_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            parent.get_str("runtime_image").unwrap(),
            retained.runtime_version
        );
        let predecessor = bson::serialize_to_document(pause_lease).unwrap();
        assert_eq!(
            parent
                .get_document("op_revive_predecessor_operation")
                .unwrap(),
            &predecessor,
        );
        let mut held = command.clone();
        held.revision += 1;
        assert_eq!(
            store.get_command(command_id).await.unwrap(),
            Some(held.clone())
        );

        interval_until_ms(&store, operation.lease.lease_until_ms).await;
        fixture.backend().lose_resume.store(true, Ordering::SeqCst);
        assert!(fixture
            .worker(&different_default)
            .run_one(&active.id, SystemTime::now())
            .await
            .unwrap());
        assert_eq!(
            fixture.stored(&active.id).await.status,
            SandboxStatus::Reviving
        );
        let retry_at = fixture
            .retry_at(&active.id)
            .await
            .expect("lost Resume must schedule retry");
        // The admitted-operation query gates the retry on MongoDB's $$NOW.
        let retry_ms = retry_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        interval_until_ms(&store, i64::try_from(retry_ms).unwrap()).await;
        let claim = fixture.context(&active.id).await;
        check_claim(&operation, &claim);
        let claimed_parent = parents.find_one(parent_filter).await.unwrap().unwrap();
        assert_eq!(
            claimed_parent
                .get_document("op_revive_predecessor_operation")
                .unwrap(),
            &predecessor
        );
        assert!(store
            .read_revive_resume_replay(&claim)
            .await
            .unwrap()
            .is_some());

        let settled = fixture
            .drive(&active.id, SandboxStatus::Active, &different_default)
            .await;
        assert!(settled.in_flight_operation().is_none());
        let settled_lease = settled.operation_lease().unwrap();
        assert_eq!(settled_lease.op_fence, claim.lease.op_fence);
        assert_eq!(settled_lease.op_id, claim.lease.op_id);
        assert_eq!(settled.lifecycle.home, paused.lifecycle.home);
        let reopened = settled.runtime.as_ref().unwrap();
        assert_eq!(reopened.runtime_id, retained.runtime_id);
        assert_eq!(reopened.runtime_version, retained.runtime_version);
        assert_ne!(reopened.boot_id, retained.boot_id);
        assert_eq!(reopened.boot_id.as_ref().unwrap().len(), 32);
        assert_eq!(
            reopened.provision_generation,
            Some(claim.runtime_generation)
        );
        let child = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(child.status, AgentStatus::Ready);
        assert!(child.operation_lease().is_none());
        assert_eq!(child.operation_fence(), parked_lease.op_fence);
        let child_row = fixture
            .database()
            .collection::<Document>("agents")
            .find_one(doc! {"_id": child.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            child_row.get_document("op_lease").unwrap(),
            &bson::serialize_to_document(parked_lease).unwrap()
        );
        let attachment = child_row.get_document("runtime_attachment").unwrap();
        assert_eq!(
            attachment.get_str("runtime_id").unwrap(),
            reopened.runtime_id
        );
        assert_eq!(
            attachment.get_str("boot_id").unwrap(),
            reopened.boot_id.as_deref().unwrap()
        );
        let generation = i64::try_from(claim.runtime_generation).unwrap();
        assert_eq!(
            attachment.get_i64("provision_generation").unwrap(),
            generation
        );
        assert_eq!(
            attachment.get_i64("conversation_generation").unwrap(),
            generation
        );
        assert_eq!(
            attachment.get_str("conversation_id").unwrap(),
            parked.conversation.conversation_id.as_deref().unwrap()
        );
        assert_eq!(
            child_row.get_document("agent_settled_operation").unwrap(),
            &doc! {
                "operation_id": &parked_lease.op_id,
                "op_fence": i64::try_from(parked_lease.op_fence).unwrap(),
                "observation_generation": i64::try_from(child.revision).unwrap(),
            }
        );
        assert_eq!(
            child.conversation.conversation_id,
            parked.conversation.conversation_id
        );
        assert_eq!(
            child.conversation.runtime_generation,
            Some(claim.runtime_generation)
        );
        held.revision += 1;
        assert_eq!(
            store.get_command(command_id).await.unwrap(),
            Some(held.clone())
        );
        let command_row = fixture
            .database()
            .collection::<Document>("agent_commands")
            .find_one(doc! {"_id": command_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(command_row.get_str("status").unwrap(), "queued");
        assert!(!command_row.contains_key("revive_operation"));
        let calls = fixture.backend().calls.snapshot();
        for effect in ["create", "suspend", "resume", "resume-replay"] {
            assert_eq!(
                calls.iter().filter(|call| call.as_str() == effect).count(),
                1,
                "{effect}"
            );
        }

        store
            .assert_command_revive_terminal_replay(&claim, &operation, &agent.id, command_id)
            .await;
        assert!(!fixture
            .worker(&different_default)
            .run_one(&active.id, SystemTime::now())
            .await
            .unwrap());
        assert_eq!(fixture.backend().calls.snapshot(), calls);
        assert_eq!(fixture.stored(&active.id).await, settled);
        assert_eq!(store.get_command(command_id).await.unwrap(), Some(held));
        fixture.finish().await;
        (reviving, paused)
    }
}

async fn create_with_empty_bootstrap_roster(fixture: &FencedNativeFixture) -> Sandbox {
    let database = fixture.database();
    let profiles = MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap();
    let workspace = seed_empty_workspace_profile(&profiles, 0).await;
    let profile = seed_sandbox_profile_with_capacity(
        &profiles,
        SandboxProfileId("sbp_command_revive".into()),
        vec![],
        vec![workspace],
        layer3_adapter::SandboxCapacity {
            cpu_millis: 1_000,
            memory_mib: 2_048,
        },
        None,
    )
    .await;
    let revision = profiles
        .sandbox_profile_revision(&profile.id, profile.revision)
        .await
        .unwrap()
        .unwrap();
    let mut sandbox = fixture.provider.harness.create().await;
    sandbox.profile = SandboxProfileSnapshot::from(&revision);
    fixture.admit_create(sandbox).await
}

fn check_claim(admitted: &OperationContext, claim: &OperationContext) {
    assert_eq!(claim.lease.op_id, admitted.lease.op_id);
    assert_eq!(claim.lease.originating_fence(), admitted.lease.op_fence);
    assert_eq!(claim.lease.op_fence, admitted.lease.op_fence + 1);
    assert_eq!(claim.lease.owner_member, "fixture-member");
    assert_eq!(claim.owner_epoch, admitted.owner_epoch + 1);
    assert_eq!(claim.runtime_generation, admitted.runtime_generation);
    assert_eq!(claim.attempt, admitted.attempt + 1);
}

async fn interval_until_ms(store: &crate::store::MongoSandboxStore, deadline_ms: i64) {
    let phases = store.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let remaining = deadline_ms.saturating_sub(now_ms);
    if remaining > 0 {
        tokio::time::sleep(Duration::from_millis(u64::try_from(remaining).unwrap() + 1)).await;
    }
}
