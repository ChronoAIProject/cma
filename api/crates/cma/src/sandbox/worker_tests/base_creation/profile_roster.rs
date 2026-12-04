//! A Create publishes its pinned Agent roster with the Sandbox, so the first
//! GET that offers Pause is also the first moment Pause can be admitted.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::phase_c_log::Attempt;
use super::phase_c_probe::PhaseCProbe;
use super::public_pause::{assert_public_pause_refused, AutomaticPauseOff};
use super::roster_fixtures::{
    assert_complete_roster, assert_failed_create, assert_nothing_published, assert_rollback_fenced,
    break_second_revision, conflict_slot, drive_rollback_commit, journal_original_allocation,
    lift_conflict, observe_withheld, run_until_failed, run_until_rollback_fenced, slot_key,
    two_slot_create,
};
use super::*;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::sandbox::{LiveAgentRegistry, SandboxReconciler};
use crate::store::MongoProfileStore;
use layer2_core::sandbox::store::{
    AgentStore, PageRequest, SandboxLifecycleCommand, SandboxLifecycleCommandDisposition,
    SandboxLifecycleCommandResult, SandboxLifecycleCommandStore, SandboxStoreError, WorkspaceStore,
};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentService, AgentStatus, Workspace, WorkspaceStatus,
};
use layer2_core::DEFAULT_AGENT_PROFILE_ID;
use mongodb::bson::{doc, Document};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// A real Create of the default Workspace Profile, which pins one Agent.
async fn provisioned(fixture: &FencedNativeFixture) -> (Sandbox, Workspace) {
    let created = fixture.create_with_default_profile_agent().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    let workspaces = fixture
        .store
        .list_workspaces(&active.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    let [workspace] = workspaces.as_slice() else {
        panic!("Create publishes exactly its default Workspace: {workspaces:?}");
    };
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    let pinned = &workspace.profile.content.agent_profiles;
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id.as_str(), DEFAULT_AGENT_PROFILE_ID);
    (active, workspace.clone())
}

async fn admitted(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> Vec<Agent> {
    let page = fixture
        .store
        .list_agents(&sandbox.owner, &PageRequest::default())
        .await
        .unwrap();
    assert!(page.next.is_none());
    page.items
        .into_iter()
        .filter(|agent| agent.sandbox_id == sandbox.id)
        .collect()
}

fn assert_pinned_default(agents: &[Agent], workspace: &Workspace) {
    let [agent] = agents else {
        panic!("exactly the pinned default Agent is admitted: {agents:?}");
    };
    assert_eq!(agent.workspace_id, workspace.id);
    assert_eq!(agent.origin, AgentOrigin::WorkspaceProfile { index: 0 });
    assert_eq!(agent.profile.id.as_str(), DEFAULT_AGENT_PROFILE_ID);
}

/// Composed as production does: the same adapter offers the capabilities
/// both Create and reconciliation record in a slot's admission identity.
async fn profile_agents(fixture: &FencedNativeFixture) -> Arc<AgentService> {
    let database = fixture.database();
    let profiles = MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap();
    let adapter = fixture.adapter(NATIVE_POOL_FIXTURE_IMAGE);
    AgentService::new(
        fixture.store.clone(),
        Arc::new(profiles),
        Arc::new(LiveAgentRegistry::default()),
        crate::sandbox::runtime_capabilities(adapter.capabilities()),
    )
}

fn owner_pause(sandbox: &Sandbox) -> SandboxLifecycleCommand {
    SandboxLifecycleCommand::pause(
        sandbox.id.clone(),
        sandbox.owner.clone(),
        layer2_core::now_rfc3339(),
        None,
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn create_publishes_the_pinned_roster_before_the_first_eligible_pause() {
    use axum::body::{to_bytes, Body};
    use axum::http::{Method, Request, StatusCode};
    use layer1_public::rest::{hierarchy_router, HierarchyState};
    use layer1_public::AuthenticatedSubject;
    use layer2_core::profiles::store::InMemoryProfileStore;
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxService, WorkspaceService,
    };
    use layer2_core::{Authorization, Capability};
    use tower::ServiceExt as _;

    // No reconciler is composed and automatic pause is disabled: only the
    // Create publication can have admitted the pinned Agent.
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    let database = fixture.database();
    let profiles = Arc::new(InMemoryProfileStore::default());
    let service = SandboxService::with_policy_source(
        fixture.store.clone(),
        profiles.clone(),
        Arc::new(AutomaticPauseOff(fixture.policy())),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let operations = crate::store::operation::MongoOperationStore::open_for_test(
        database.client(),
        database.name(),
    )
    .await
    .unwrap();
    let app = hierarchy_router(HierarchyState::new(
        service,
        WorkspaceService::new(fixture.store.clone(), profiles),
        HierarchyReadService::new(fixture.store.clone()),
        Arc::new(operations),
    ));
    let request = |method: Method, path: String, key: Option<&str>| {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        let mut request = request.body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(active.owner.clone()));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        app.clone().oneshot(request)
    };

    let shown = request(
        Method::GET,
        format!("/api/v1/sandboxes/{}", active.id),
        None,
    )
    .await
    .unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(shown.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(body["status"], "active");
    assert_eq!(body["lifecycle"]["pause"]["allowed"], true);

    let paused = request(
        Method::POST,
        format!("/api/v1/sandboxes/{}/pause", active.id),
        Some("pause-at-first-eligible-get"),
    )
    .await
    .unwrap();
    let status = paused.status();
    let body = to_bytes(paused.into_body(), 65536).await.unwrap();
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let pausing = fixture.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(
        pausing.in_flight_operation().unwrap().op_kind,
        MajorOpKind::PauseSandbox
    );
    let agents = admitted(&fixture, &active).await;
    assert_pinned_default(&agents, &workspace);
    // Startup waits for the revived Sandbox; Pause preserves it.
    assert_eq!(agents[0].status, AgentStatus::Starting);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_pinned_slot_is_admitted_once_across_create_and_reconciliation() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    let published = admitted(&fixture, &active).await;
    assert_pinned_default(&published, &workspace);
    assert_eq!(published[0].status, AgentStatus::Starting);

    // Reconciliation retries the same slot identity and replays it.
    let agents = profile_agents(&fixture).await;
    for _ in 0..2 {
        assert_eq!(
            agents.reconcile_profile_agents(&active.id).await.unwrap(),
            0
        );
    }
    let retried = admitted(&fixture, &active).await;
    assert_pinned_default(&retried, &workspace);
    assert_eq!(retried[0].id, published[0].id);
    fixture.finish().await;
}

/// Model a Sandbox the previous release published without its roster.
async fn without_roster(fixture: &FencedNativeFixture, sandbox: &Sandbox) {
    let database = fixture.database();
    let agents = admitted(fixture, sandbox).await;
    let ids = agents
        .iter()
        .map(|agent| agent.id.as_str())
        .collect::<Vec<_>>();
    let filter = doc! {"sandbox_id": sandbox.id.as_str()};
    for collection in ["agents", "worktrees"] {
        database
            .collection::<Document>(collection)
            .delete_many(filter.clone())
            .await
            .unwrap();
    }
    database
        .collection::<Document>("agent_log")
        .delete_many(doc! {"agent_id": {"$in": ids}})
        .await
        .unwrap();
    assert!(admitted(fixture, sandbox).await.is_empty());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconciliation_completes_a_published_roster_while_automatic_pause_is_off() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    without_roster(&fixture, &active).await;
    let store = &fixture.store;

    // The incomplete roster is the refusal an owner Pause reports as 503.
    assert_eq!(
        store.schedule_sandbox_lifecycle(owner_pause(&active)).await,
        Err(SandboxStoreError::Conflict)
    );

    let reconciler = SandboxReconciler::new(
        store.clone(),
        fixture.adapter(NATIVE_POOL_FIXTURE_IMAGE),
        Arc::new(AutomaticPauseOff(fixture.policy())),
        "test".into(),
    )
    .with_profile_agents(profile_agents(&fixture).await);
    let now = SystemTime::now();
    for tick in 0..16 {
        reconciler
            .run_due(now + Duration::from_secs(tick * 15))
            .await
            .unwrap();
        if !admitted(&fixture, &active).await.is_empty() {
            break;
        }
    }
    assert_pinned_default(&admitted(&fixture, &active).await, &workspace);
    // Disabled inactivity maintenance still pauses nothing on its own.
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );

    let SandboxLifecycleCommandResult::Accepted(outcome) = store
        .schedule_sandbox_lifecycle(owner_pause(&active))
        .await
        .unwrap()
    else {
        panic!("the complete roster admits the owner Pause");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Pausing);
    fixture.finish().await;
}

/// Slot 0 stages and slot 1 is refused inside one observed Phase C
/// invocation: on its first attempt, or on its last permitted attempt after
/// two Mongo write conflicts. Every attempt aborts with confirmation and
/// commits nothing; a retry after the confirmed abort publishes the complete
/// roster, and a refusal on the last attempt fails the Create closed.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable failpoint-enabled replica set"]
async fn cold_create_roster_refusal_never_publishes_pause_eligible() {
    for refusal_attempt in [1, 3] {
        let (fixture, probe) = PhaseCProbe::fixture().await;
        // The final arm's provider journals the original allocation.
        journal_original_allocation(&fixture, refusal_attempt == 3);
        let create = two_slot_create(&fixture).await;
        conflict_slot(&fixture, &create, 1).await;
        probe.confirmed_refusal_control(&fixture, &create).await;
        let name = fixture.database().name().to_owned();
        probe
            .inject_write_conflicts_before(refusal_attempt, &name)
            .await;
        let id = &create.sandbox.id;
        let mark = probe.mark();
        let result = probe.worker(&fixture).run_one(id, SystemTime::now()).await;
        probe.release_fail_point().await;
        assert!(
            matches!(result, Err(SandboxStoreError::AgentCreationConflict)),
            "{result:?}"
        );
        let attempts = probe.attempts_since(mark);
        let count = usize::try_from(refusal_attempt).unwrap();
        assert_eq!(attempts.len(), count, "{attempts:?}");
        let (last, earlier) = attempts.split_last().unwrap();
        for attempt in earlier {
            assert!(attempt.injected_conflict(), "{attempt:?}");
            assert!(!attempt.refused_slot_one(&create), "{attempt:?}");
            assert!(attempt.abort_confirmed() && !attempt.commit_sent());
        }
        assert!(!last.injected_conflict(), "{last:?}");
        assert!(last.slot_zero_staged(&create), "{last:?}");
        assert!(last.refused_slot_one(&create), "{last:?}");
        assert!(last.abort_confirmed() && !last.commit_sent(), "{last:?}");
        let refused = last.refused_at_ms(&create).unwrap(); // its own refusal
        assert!(refused < create.operation.deadline_at_ms);
        eprintln!("same-call attempts {count}, refusal at {refused}");
        observe_withheld(&fixture, &create).await;
        assert_nothing_published(&fixture, &create, Some(1)).await;
        assert_public_pause_refused(&fixture, id).await;
        if refusal_attempt == 1 {
            lift_conflict(&fixture, &create, 1).await;
            assert_complete_roster(&fixture, &create).await;
        } else {
            // Later runs refuse again until the original deadline fences the
            // rollback; no refusal or commit falls after that deadline.
            let worker = &probe.worker(&fixture);
            run_until_rollback_fenced(&fixture, &create, worker, Duration::from_secs(240)).await;
            for attempt in probe.attempts_since(mark) {
                let at = attempt.refused_at_ms(&create);
                assert!(at.is_none_or(|at| at < create.operation.deadline_at_ms));
                assert!(!attempt.commit_sent(), "{attempt:?}");
            }
            assert_rollback_fenced(&fixture, &create, worker).await;
            assert_nothing_published(&fixture, &create, Some(1)).await;
            drive_rollback_commit(&fixture, &create, worker).await;
            assert_failed_create(&fixture, &create, RollbackCause::Deadline).await;
            assert_nothing_published(&fixture, &create, Some(1)).await;
        }
        fixture.finish().await;
    }
}

/// A slot 1 refusal whose abort the server never acknowledges leaves that
/// transaction open. Eligible sweeps on fresh sessions, with aborts
/// acknowledged again, neither commit the Create nor offer Pause while it is
/// open; once the exact session ends, the original operation publishes the
/// complete roster in its deadline.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable failpoint-enabled replica set"]
async fn cold_create_roster_refusal_requires_confirmed_abort_before_retry() {
    let (fixture, probe) = PhaseCProbe::fixture().await;
    let create = two_slot_create(&fixture).await;
    let lifetime = probe.extend_transaction_lifetime(300).await;
    conflict_slot(&fixture, &create, 1).await;
    // The ordinary refusal confirms its abort and recovers without a hold.
    probe.confirmed_refusal_control(&fixture, &create).await;
    probe.drop_abort_replies().await;
    let id = &create.sandbox.id;
    let mark = probe.mark();
    let unconfirmed = probe.worker(&fixture).run_one(id, SystemTime::now()).await;
    assert!(
        matches!(&unconfirmed, Err(SandboxStoreError::Unavailable(message))
            if message.contains("abort is unconfirmed")),
        "{unconfirmed:?}"
    );
    // The same call made exactly one attempt: no retry after the abort.
    let attempts = probe.attempts_since(mark);
    let [original] = attempts.as_slice() else {
        panic!("one Phase C transaction in the same call: {attempts:?}");
    };
    assert!(original.slot_zero_staged(&create), "{original:?}");
    assert!(original.refused_slot_one(&create), "{original:?}");
    assert!(original.aborts_unacknowledged() && !original.commit_sent());
    probe.assert_transaction_outstanding(original).await;
    // Later aborts are acknowledged; the unacknowledged one stays open.
    probe.release_fail_point().await;
    probe.assert_transaction_outstanding(original).await;
    let held = observe_withheld(&fixture, &create).await;
    assert_eq!(held.status, SandboxStatus::Provisioning);
    assert_nothing_published(&fixture, &create, Some(1)).await;
    // Clear the refusal while the original transaction is still open.
    lift_conflict(&fixture, &create, 1).await;
    // Later eligible sweeps, recorded apart from the same call: each
    // discovers and then separately claims while the original stays open.
    for sweep in 0..2 {
        let swept = probe.run_eligible_scoped_sweep(&fixture, &create).await;
        assert_ne!(swept.discovery.0, swept.claim.0, "{swept:?}");
        // A fresh Phase C attempt may start; each stops at its first write.
        assert!(
            swept.attempts.iter().all(Attempt::stopped_at_parent),
            "{swept:?}"
        );
        probe.assert_transaction_outstanding(original).await;
        probe.assert_no_create_commit();
        observe_withheld(&fixture, &create).await;
        assert_nothing_published(&fixture, &create, None).await;
        assert_public_pause_refused(&fixture, id).await;
        let outcome = &swept.outcome;
        eprintln!("later eligible sweep {sweep} ({outcome}) while the refusal is open: {swept:?}");
    }
    probe.kill_exact_session(original).await;
    let commit = probe.run_recovery_sweeps(&fixture, &create).await;
    let mut keys = commit.agent_keys();
    keys.sort();
    assert_eq!(keys, [0, 1].map(|index| slot_key(&create, index)));
    assert_complete_roster(&fixture, &create).await;
    probe.extend_transaction_lifetime(lifetime).await;
    fixture.finish().await;
}

/// A missing or undecodable exact revision fails the Create in Phase B,
/// before allocation or any Phase C transaction, with the valid pin kept
/// unpublished; an empty Workspace profile publishes normally.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_create_unresolved_pinned_revision_never_publishes_pause_eligible() {
    for missing in [true, false] {
        let (fixture, probe) = PhaseCProbe::fixture().await;
        let create = two_slot_create(&fixture).await;
        let reason = break_second_revision(&fixture, &create, missing).await;
        let pins = &create.profile.content.agent_profiles;
        let read = fixture
            .store
            .read_pinned_agent_revisions(&create.profile)
            .await;
        let expected = format!(
            "pinned Agent Profile {} revision is {reason}",
            pins[1].id.as_str()
        );
        assert!(
            matches!(&read, Err(SandboxStoreError::Corrupt(message)) if *message == expected),
            "{read:?}"
        );
        assert_eq!(admitted_pins(&fixture, &create.sandbox).await, *pins);
        let worker = &probe.worker(&fixture);
        let bound = Duration::from_secs(60);
        let (_, refused) = run_until_failed(&fixture, &create, worker, bound).await;
        assert!(refused.is_none(), "the broken pin reached Phase C");
        assert!(probe.attempts().is_empty(), "a Phase C transaction ran");
        let calls = fixture.backend().calls.snapshot();
        assert!(!calls.iter().any(|call| call == "create"), "{calls:?}");
        assert!(fixture
            .runtime_observations()
            .bootstrap_requests()
            .is_empty());
        assert_nothing_published(&fixture, &create, None).await;
        assert_failed_create(&fixture, &create, RollbackCause::EffectRefused).await;
        fixture.finish().await;
    }
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    assert!(active.pause_eligibility().is_ok());
    assert!(admitted(&fixture, &active).await.is_empty());
    fixture.finish().await;
}

/// The pins of the Workspace the Create admitted, read back from its seed.
async fn admitted_pins(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
) -> Vec<layer2_core::profiles::AgentProfileRef> {
    let rows = fixture.database().collection::<Document>("sandboxes");
    let row = rows.find_one(doc! {"_id": sandbox.id.as_str()}).await;
    let row = row.unwrap().unwrap();
    let seed = row.get_document("op_create_workspace").unwrap();
    let profile = seed.get_document("profile").unwrap().clone();
    let profile: layer2_core::profiles::WorkspaceProfileSnapshot =
        mongodb::bson::deserialize_from_document(profile).unwrap();
    profile.content.agent_profiles
}
