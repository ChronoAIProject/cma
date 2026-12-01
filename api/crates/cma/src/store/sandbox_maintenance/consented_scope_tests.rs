//! Stale queued scope approvals must be rejected before shared Sandbox downtime.
use super::tests::record;
use super::*;
use crate::store::agent_access_requests::tests::approved_fixture;
use crate::store::agent_access_requests::{AgentAccessProgress, AgentAccessRecord};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_access_tool::AgentAccessProposal;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use layer2_core::sandbox::{AgentStatus, SandboxWorkState, SandboxWorkStep};
use layer2_core::ServiceId;

async fn approve_calendar(
    store: &MongoSandboxStore,
    first: &AgentAccessRecord,
    key: &str,
    services: Vec<ServiceId>,
) -> AgentAccessRecord {
    let request = store
        .request_agent_access(
            first.requester.clone(),
            AgentAccessProposal {
                retry_of: None,
                request_key: key.into(),
                services: vec!["calendar".into()],
                reason: "Read the owner's calendar".into(),
            },
        )
        .await
        .unwrap();
    store
        .approve_agent_access(
            &request.requester.owner,
            &request.requester.agent_id,
            &request.id,
            services,
            &[],
            AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "personal:fixture".into(),
                policy_revision: 1,
                grant_revision: None,
            },
            key,
        )
        .await
        .unwrap()
}

// The store admits real pause/grant/revival transactions. Runtime effects and
// command delivery are fixture completions; this test does not contact a runtime.
async fn complete_first(store: &MongoSandboxStore, first: &AgentAccessRecord) {
    let lease = first.lease.as_ref().unwrap();
    store.schedule_access_request_pause(lease).await.unwrap();
    let mut sandbox = store
        .get_sandbox(&first.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    sandbox.lifecycle.operation = None;
    sandbox.work = SandboxWorkState::new(SandboxWorkStep::None, layer2_core::now_rfc3339());
    sandbox.revision += 1;
    revival_tests::qualify_paused_home(&mut sandbox, first);
    revival_tests::save_parent(store, &sandbox).await;
    let record = store.read_access_request(&first.id).await.unwrap().unwrap();
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Pausing,
            AgentAccessPhase::Granting,
            record.progress,
        )
        .await
        .unwrap();
    store.grant_access_request_services(lease).await.unwrap();
    revival_tests::schedule_revival(store, lease, &first.requester.sandbox_id)
        .await
        .unwrap();
    let mut sandbox = store
        .get_sandbox(&first.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    sandbox.status = SandboxStatus::Active;
    let mut runtime = *sandbox.lifecycle.suspended_runtime.take().unwrap();
    runtime.provision_generation = Some(sandbox.lifecycle.runtime_generation_high_water);
    runtime.boot_id = Some("b".repeat(32));
    sandbox.runtime = Some(runtime);
    sandbox.lifecycle.operation = None;
    sandbox.lifecycle.home_recovery = None;
    sandbox.lifecycle.paused_notice = None;
    sandbox.work = SandboxWorkState::new(SandboxWorkStep::None, layer2_core::now_rfc3339());
    sandbox.credential.key_generation += 1;
    let current = sandbox.credential.current.as_mut().unwrap();
    current.generation = sandbox.credential.key_generation;
    current.provider_key_id = "first-grant-delivered".into();
    sandbox.credential.delivered = true;
    sandbox.revision += 1;
    revival_tests::save_parent(store, &sandbox).await;
    let record = store.read_access_request(&first.id).await.unwrap().unwrap();
    let mut progress = record.progress;
    progress.delivered_credential = sandbox.credential.current.clone();
    progress.delivered_runtime = sandbox.runtime.clone();
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Reviving,
            AgentAccessPhase::Notifying,
            progress.clone(),
        )
        .await
        .unwrap();
    progress.notification_command_id = Some(AgentCommandId("first-notification-delivered".into()));
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Notifying,
            AgentAccessPhase::Notifying,
            progress.clone(),
        )
        .await
        .unwrap();
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Notifying,
            AgentAccessPhase::Succeeded,
            progress,
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stale_additive_approval_cannot_pause_after_a_different_request_expands_scope() {
    let (client, name, store, first) = access::tests::approved_fixture().await;
    let second = approve_calendar(
        &store,
        &first,
        "second-calendar",
        vec![ServiceId::new("calendar")],
    )
    .await;
    assert_eq!(
        first.approved_services().unwrap(),
        &[ServiceId::new("github")]
    );
    assert_eq!(
        second.approved_services().unwrap(),
        &[ServiceId::new("calendar")]
    );
    complete_first(&store, &first).await;
    let claimed = store
        .claim_access_request("second-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, second.id);
    let lease = claimed.lease.as_ref().unwrap();
    let waiting = store
        .advance_access_request(
            lease,
            AgentAccessPhase::Connecting,
            AgentAccessPhase::WaitingQuiet,
            AgentAccessProgress::default(),
        )
        .await
        .unwrap();
    let before = store
        .get_sandbox(&first.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.status, SandboxStatus::Active);
    assert_eq!(
        before.credential.effective_reaches(),
        vec![ServiceId::new("github")]
    );
    let events = store.sandbox_events(&before.id, 0, 100).await.unwrap();
    assert_eq!(
        store.schedule_access_request_pause(lease).await,
        Err(AgentAccessError::Invalid)
    );
    // The entire transaction rolls back, including any credential or pause event.
    assert_eq!(
        store.get_sandbox(&before.id).await.unwrap(),
        Some(before.clone())
    );
    assert_eq!(
        store.sandbox_events(&before.id, 0, 100).await.unwrap(),
        events
    );
    assert_eq!(
        store.read_access_request(&second.id).await.unwrap(),
        Some(waiting)
    );
    // Invalid is terminal in the access worker. It cannot leave the Sandbox paused
    // or silently widen this approval to include the first request's service.
    let failed = store
        .fail_access_request(lease, "access_update_cannot_continue")
        .await
        .unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(failed.decision, second.decision);
    assert_eq!(failed.requester, second.requester);
    assert!(failed.progress.pause_operation_id.is_none());
    assert_eq!(
        store.get_sandbox(&before.id).await.unwrap(),
        Some(before.clone())
    );

    // A genuinely new owner approval that includes the current scope can proceed.
    let fresh = approve_calendar(
        &store,
        &first,
        "calendar-with-current-scope",
        vec![ServiceId::new("calendar"), ServiceId::new("github")],
    )
    .await;
    let claimed = store
        .claim_access_request("fresh-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, fresh.id);
    let lease = claimed.lease.as_ref().unwrap();
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Connecting,
            AgentAccessPhase::WaitingQuiet,
            AgentAccessProgress::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.schedule_access_request_pause(lease).await.unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn routed_consented_pause_binds_children_and_progress_to_one_operation() {
    let (client, name, store, mut approved) = approved_fixture().await;
    let sandbox_id = approved.requester.sandbox_id.clone();
    let mut running = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    super::revival_tests::qualify_paused_home(&mut running, &approved);
    running.runtime = running
        .lifecycle
        .suspended_runtime
        .take()
        .map(|runtime| *runtime);
    running.lifecycle.home_recovery = None;
    approved.requester.runtime = running.runtime.clone().unwrap();
    super::revival_tests::save_parent(&store, &running).await;
    store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox_id.as_str()},
            doc! {"$set": {"owner_epoch": 1_i64}},
        )
        .await
        .unwrap();
    store
        .agent_access_requests
        .replace_one(
            doc! {"_id": &approved.id},
            access::document(&approved).unwrap(),
        )
        .await
        .unwrap();
    let lease = approved.lease.as_ref().unwrap();
    let events = store
        .sandbox_events(&sandbox_id, 0, 100)
        .await
        .unwrap()
        .len();
    assert_eq!(
        store
            .schedule_consented_access_pause(lease, &sandbox_id, "fixture-manager", 2)
            .await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(record(&store, &approved.id).await, approved);
    assert_eq!(
        store
            .get_agent(&approved.requester.agent_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Ready
    );

    let (outcome, operation_id) = store
        .schedule_consented_access_pause(lease, &sandbox_id, "fixture-manager", 1)
        .await
        .unwrap();
    assert_eq!(outcome, SandboxMaintenanceOutcome::Scheduled);
    let pausing = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    let admitted = pausing.operation_lease().unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(operation_id.as_deref(), Some(admitted.op_id.as_str()));
    assert_eq!(
        record(&store, &approved.id)
            .await
            .progress
            .pause_operation_id,
        operation_id
    );
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(
        store
            .get_agent(&approved.requester.agent_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened
            .schedule_consented_access_pause(lease, &sandbox_id, "fixture-manager", 1)
            .await
            .unwrap(),
        (SandboxMaintenanceOutcome::AlreadyScheduled, operation_id)
    );
    assert_eq!(
        reopened
            .sandbox_events(&sandbox_id, 0, 100)
            .await
            .unwrap()
            .len(),
        events + 1
    );
    client.database(&name).drop().await.unwrap();
}

use crate::store::sandbox_events::append_in_transaction;
use crate::store::sandbox_maintenance::evidence::live_activities;
use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{apply_consented_quiet_pause, SandboxMaintenanceApplication},
    Agent,
};

pub(super) struct HistoricalPause<'a> {
    pub(super) current: &'a Sandbox,
    pub(super) agents: &'a [Agent],
    pub(super) record: &'a AgentAccessRecord,
    pub(super) requested_at: &'a str,
    pub(super) last_seq: u64,
}

pub(super) enum HistoricalPauseOutcome {
    Complete(SandboxMaintenanceOutcome),
    Admitted(Box<(Sandbox, SandboxEvent, String)>),
}

pub(super) async fn stage_historical_pause(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    input: HistoricalPause<'_>,
) -> Result<HistoricalPauseOutcome, Error> {
    let HistoricalPause {
        current,
        agents,
        record,
        requested_at,
        last_seq,
    } = input;
    // Another approved request may have expanded this shared Sandbox
    // while this one waited. Reject stale consent before downtime;
    // the later grant must not discover it after pausing the runtime.
    let approved = record.approved_services()?;
    if current
        .credential
        .effective_reaches()
        .iter()
        .any(|service| !approved.contains(service))
    {
        return Err(AgentAccessError::Invalid.into());
    }
    let activities = live_activities(store, agents, session, requested_at).await?;
    let admission =
        apply_consented_quiet_pause(current, &activities, &record.requester.owner, requested_at)
            .map_err(domain)?;
    let SandboxMaintenanceApplication::Persist {
        expected_revision,
        sandbox,
        event,
    } = admission
    else {
        let SandboxMaintenanceApplication::Complete(outcome) = admission else {
            unreachable!()
        };
        return Ok(HistoricalPauseOutcome::Complete(outcome));
    };
    if store
        .legacy_reuse_blocks_quiescence(current, &sandbox, session)
        .await
        .map_err(driver)?
    {
        return Ok(HistoricalPauseOutcome::Complete(
            SandboxMaintenanceOutcome::NotEligible,
        ));
    }
    let mut sandbox = *sandbox;
    let operation = sandbox
        .lifecycle
        .operation
        .as_ref()
        .ok_or(AgentAccessError::Unavailable)?
        .authority()
        .operation_id
        .clone();
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        operation.clone(),
        MajorOpKind::PauseSandbox,
        "fixture-manager".into(),
        DateTime::now().timestamp_millis(),
    )
    .ok_or(AgentAccessError::Conflict)?;
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    let mut fields = sandbox_replacement_fields(&sandbox).map_err(domain)?;
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&lease).unwrap(),
    );
    fields.insert("owner_epoch", 1_i64);
    let result = store.sandboxes.update_one(
        crate::store::work_schema::query(doc! {
            "_id": current.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": { "$exists": false },
            "revision": signed(expected_revision, "consented Pause revision").map_err(|_| AgentAccessError::Conflict)?,
            "last_seq": signed(last_seq, "consented Pause event sequence").map_err(|_| AgentAccessError::Conflict)?,
        }),
        crate::store::work_lease_update::replacement(fields),
    ).session(&mut *session).await.map_err(driver)?;
    if result.matched_count != 1 {
        return Err(AgentAccessError::Conflict.into());
    }
    crate::store::sandbox_usage::save::record_saved(store, session, &sandbox, expected_revision)
        .await
        .map_err(ApplyError::from)?;
    let event = append_in_transaction(store, session, &current.id, requested_at.to_owned(), event)
        .await
        .map_err(ApplyError::from)?;
    Ok(HistoricalPauseOutcome::Admitted(Box::new((
        sandbox, event, operation,
    ))))
}

impl MongoSandboxStore {
    /// Seed historical paused workflows for recovery tests; new approvals update live.
    /// A consented pause never interrupts active/queued Agent work and cannot
    /// outlive the exact durable access-request lease that authorizes it.
    pub(crate) async fn schedule_access_request_pause(
        &self,
        lease: &AgentAccessLease,
    ) -> Result<SandboxMaintenanceOutcome, AgentAccessError> {
        self.schedule_access_lifecycle(lease, Action::HistoricalPause)
            .await
            .map(|(outcome, _)| outcome)
    }
}
