use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::{OperationClaim, OperationReservation, OperationStore};
use layer3_adapter::agent_sandbox::NativePoolControl;
use layer3_adapter::HomeVolumeStore;
use serde_json::Value;
use tower::ServiceExt;

pub(super) struct Operations;

#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, _: &OperationClaim) -> Result<OperationReservation, StoreError> {
        Ok(OperationReservation::Acquired)
    }

    async fn complete(&self, _: &OperationClaim, _: Vec<u8>) -> Result<(), StoreError> {
        Ok(())
    }
}

fn router(fixture: &Fixture) -> Router {
    layer1_public::rest::hierarchy_router(hierarchy_state(fixture))
}

pub(super) fn hierarchy_state(fixture: &Fixture) -> layer1_public::rest::HierarchyState {
    use layer1_public::rest::HierarchyState;
    use layer2_core::sandbox::{HierarchyReadService, WorkspaceService};
    HierarchyState::new(
        SandboxService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            fixture.harness.policy.clone(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
        ),
        HierarchyReadService::new(fixture.harness.store.clone()),
        Arc::new(Operations),
    )
}

async fn public_call(
    app: &Router,
    id: &SandboxId,
    method: Method,
    subject: &str,
    expected: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/sandboxes/{id}"))
        .header("Idempotency-Key", uuid::Uuid::new_v4().to_string())
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(SubjectId::new(subject)));
    request.extensions_mut().insert(Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

async fn refused_reopen_then_owner_delete(idle: bool) {
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveRollback;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{
        is_inactivity_pause_candidate, AgentLogEntry, AgentLogKind, SandboxAgentActivity,
    };
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let fixture = Fixture::new().await;
    let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    let native = fixture::NativeFixture::new(&mut parent).await;
    let original = parent.lifecycle.home.clone();
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let opened = now - Duration::from_secs(901);
    let mut agent = lifecycle_queue_tests::ready_agent(&parent, opened);
    agent.conversation.runtime_generation = parent.runtime.as_ref().unwrap().provision_generation;
    let notice = if idle {
        parent.last_activity_at = rfc3339_at(opened);
        agent.conversation.last_seq = 1;
        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: 1,
            appended_at: rfc3339_at(opened),
            kind: AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        };
        let activity = SandboxAgentActivity::from_live_agent(&agent, Some(&entry)).unwrap();
        assert!(!is_inactivity_pause_candidate(
            &parent,
            std::slice::from_ref(&activity),
            &rfc3339_at(opened + Duration::from_secs(900)),
            900
        ));
        assert!(is_inactivity_pause_candidate(
            &parent,
            &[activity],
            &at,
            900
        ));
        Some(layer2_core::sandbox::inactivity_pause_notice(900))
    } else {
        None
    };
    let pause = retirement_tests::retirement_fixture_lease(
        &parent,
        MajorOpKind::PauseSandbox,
        "member",
        now_ms,
    );
    parent
        .begin_pause(at.clone(), notice, pause.clone())
        .unwrap();
    {
        let mut state = native.api.state.lock().unwrap();
        state.rows.remove(api::POD).unwrap();
        state.rows.get_mut(api::MEMBER).unwrap()["spec"]["operatingMode"] =
            serde_json::json!("Suspended");
    }
    parent
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at.clone())
        .unwrap();
    let mut lease = retirement_tests::retirement_fixture_lease(
        &parent,
        MajorOpKind::ReviveSandbox,
        "member",
        now_ms,
    );
    parent.begin_revive(at.clone(), lease.clone()).unwrap();
    agent.status = AgentStatus::Paused;
    let source = parent.retained_runtime_binding().unwrap().clone();
    let handle = RuntimeHandle::new(&source.runtime_id);
    let home = parent
        .retained_home_recovery()
        .unwrap()
        .home_identity
        .clone();
    let generation = parent.lifecycle.runtime_generation_high_water + 1;
    let runtime = RuntimeIdentity {
        sandbox_id: parent.id.to_string(),
        generation,
        boot_id: "b".repeat(32),
        home_identity: home.clone(),
    };
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &lease,
        runtime.clone(),
        &agent,
        vec![],
        now_ms,
    );
    let admitted = batch.dispatch_identity(&handle).unwrap();
    let receiver = k1_mongo::ReopenReceiver::new(runtime, native.adapter.clone());
    assert!(
        matches!(batch.send(&receiver, &handle, &admitted).await, Err(layer3_adapter::AdapterError::Rejected(message)) if message == "fixture retained conversation rejected")
    );

    lease.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(lease.clone()));
    let ctx = OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: generation,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: original.as_ref().unwrap().request.volume_id.clone(),
            claim: None,
            controller: None,
        },
    };
    let request =
        crate::sandbox::runtime_attachment::retained_runtime_request(&parent, &source, "test")
            .unwrap();
    native
        .adapter
        .verify_suspended_runtime(&request)
        .await
        .unwrap();
    let mut paused =
        RetainedReviveRollback::fixture_paused_after_refusal(&parent, ctx, &at).unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, original);
    assert_eq!(paused.retained_runtime_binding(), Some(&source));
    paused.revision = 1;
    fixture
        .harness
        .store
        .create_sandbox(paused.clone())
        .await
        .unwrap();
    let app = router(&fixture);
    let view = public_call(
        &app,
        &paused.id,
        Method::GET,
        paused.owner.as_str(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(view["status"], "paused");
    assert_eq!(view["lifecycle"]["revive"]["allowed"], true);
    public_call(
        &app,
        &paused.id,
        Method::DELETE,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    let receipt = public_call(
        &app,
        &paused.id,
        Method::DELETE,
        paused.owner.as_str(),
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(receipt["status"], "retiring");
    let retiring = fixture.harness.stored(&paused.id).await;
    let attachment = original.as_ref().unwrap().attachment().unwrap();
    let original_cleanup = crate::sandbox::home::native_retirement_cleanup(&attachment).unwrap();
    let pools = native
        .adapter
        .native_pools_for_home(&original_cleanup.request.home)
        .unwrap()
        .unwrap();
    let first = {
        let store = fixture.harness.store.clone();
        let id = parent.id.clone();
        let mut state = native.api.state.lock().unwrap();
        state.before_delete = Some(Box::new(move || {
            let store = store.clone();
            let id = id.clone();
            Box::pin(async move {
                let pending = store.get_sandbox(&id).await.unwrap().unwrap();
                assert_eq!(pending.status, SandboxStatus::Retiring);
                assert!(!pending.lifecycle.home.unwrap().released);
            })
        }));
        state.lose_member_delete = true;
        state.calls.len()
    };
    let plan = pools.plan_cleanup(&original_cleanup).await.unwrap();
    assert!(pools.cleanup(&plan).await.is_err());
    assert_eq!(fixture.harness.stored(&paused.id).await, retiring);
    pools.cleanup(&plan).await.unwrap();
    native
        .adapter
        .home_volumes()
        .unwrap()
        .confirm_allocation_absent(&attachment)
        .await
        .unwrap();
    let state = native.api.state.lock().unwrap();
    let deleted: Vec<_> = state.calls[first..]
        .iter()
        .filter(|(method, _)| method == "DELETE")
        .map(|(_, path)| path.as_str())
        .collect();
    assert_eq!(deleted, [native.claim_path.as_str(), api::MEMBER]);
    for path in [
        native.claim_path.as_str(),
        api::MEMBER,
        api::POD,
        api::VOLUME,
    ] {
        assert!(!state.rows.contains_key(path));
    }
}

#[tokio::test]
async fn conversation_reopen_rejection_then_owner_delete_converges_after_lost_reply() {
    refused_reopen_then_owner_delete(false).await;
}

#[tokio::test]
async fn owner_delete_fences_a_silent_inflight_reopen_and_competing_worker() {
    held_reopen_during_owner_delete(false).await;
}

async fn held_reopen_during_owner_delete(peer: bool) {
    use crate::sandbox::worker::belongs_to_sandbox_reopen;
    use crate::sandbox::worker::lifecycle::reopen_owned::{ReopenAttempt, ReopenAuthority};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let fixture = Fixture::new().await;
    let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    let at = layer2_core::now_rfc3339();
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let pause = retirement_tests::retirement_fixture_lease(
        &parent,
        MajorOpKind::PauseSandbox,
        "first",
        now_ms,
    );
    parent.begin_pause(at.clone(), None, pause.clone()).unwrap();
    parent
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at.clone())
        .unwrap();
    let first = retirement_tests::retirement_fixture_lease(
        &parent,
        MajorOpKind::ReviveSandbox,
        "first",
        now_ms,
    );
    parent.begin_revive(at.clone(), first.clone()).unwrap();
    let (lease, dispatch_ms) = if peer {
        let peer = first
            .take_over("peer".into(), first.lease_until_ms)
            .unwrap();
        parent.hydrate_operation_lease(Some(peer.clone()));
        (peer, first.lease_until_ms)
    } else {
        (first, now_ms)
    };
    parent.revision = 1;
    fixture
        .harness
        .store
        .create_sandbox(parent.clone())
        .await
        .unwrap();
    let mut agent = lifecycle_queue_tests::ready_agent(&parent, SystemTime::now());
    agent.status = AgentStatus::Paused;
    agent.conversation.runtime_generation = parent
        .retained_runtime_binding()
        .unwrap()
        .provision_generation;
    let runtime = RuntimeIdentity {
        sandbox_id: parent.id.to_string(),
        generation: parent.lifecycle.runtime_generation_high_water + 1,
        boot_id: "b".repeat(32),
        home_identity: parent
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
    };
    let adapter = SandboxWorker::retained_reopen_fixture_runtime(runtime.clone(), false);
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &lease,
        runtime.clone(),
        &agent,
        vec![],
        dispatch_ms,
    );
    let operation = batch.request().request.rt_op_id.clone();
    let handle = RuntimeHandle::new(&parent.retained_runtime_binding().unwrap().runtime_id);
    let admitted = batch.dispatch_identity(&handle).unwrap();
    assert!(belongs_to_sandbox_reopen(
        &parent,
        &operation,
        lease.op_fence
    ));
    let app = router(&fixture);
    let owner = parent.owner.as_str();
    let (dispatched, retiring) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            batch.send(&adapter, &handle, &admitted),
            adapter.before_releasing_reply(async {
                let view = public_call(&app, &parent.id, Method::GET, owner, StatusCode::OK).await;
                assert_eq!(
                    view["lifecycle"]["result"]["actions"],
                    serde_json::json!(["observe", "retire"])
                );
                public_call(
                    &app,
                    &parent.id,
                    Method::DELETE,
                    "other",
                    StatusCode::NOT_FOUND,
                )
                .await;
                let receipt = public_call(
                    &app,
                    &parent.id,
                    Method::DELETE,
                    owner,
                    StatusCode::ACCEPTED,
                )
                .await;
                assert_eq!(receipt["status"], "retiring");
                fixture.harness.stored(&parent.id).await
            })
        )
    })
    .await
    .expect("owner DELETE must complete while the reopen reply is held");
    let sealed = retiring.in_flight_operation().unwrap();
    assert_eq!(sealed.op_kind, MajorOpKind::RetireSandbox);
    assert!(sealed.op_fence > lease.op_fence);
    assert_eq!(retiring.lifecycle.home, parent.lifecycle.home);
    assert!(!belongs_to_sandbox_reopen(
        &retiring,
        &operation,
        lease.op_fence
    ));
    let observed = dispatched.unwrap();
    assert!(matches!(
        observed.verify_publication(&ReopenAuthority {
            lease: sealed, originating_fence: sealed.originating_fence(), owner_epoch: 1,
            runtime, attempt: ReopenAttempt::Revive, now_ms: dispatch_ms,
        }, &handle, &[agent]),
        Err(layer3_adapter::AdapterError::StaleFence { current_fence }) if current_fence == sealed.op_fence
    ));
    let replay = public_call(
        &app,
        &parent.id,
        Method::DELETE,
        owner,
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(replay["status"], "retiring");
    assert_eq!(fixture.harness.stored(&parent.id).await, retiring);
    assert_eq!(adapter.executions(), 1);
}

mod local_lifecycle_tests;

pub(super) mod k1_mongo;
