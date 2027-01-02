//! Report observed provisioning gates without waiting for the whole Agent.
use super::*;
use layer2_core::sandbox::{store::AgentLogStore, Agent, AgentLogEntry, AgentLogKind, AgentStatus};

#[path = "agent_lifecycle_readiness.rs"]
mod readiness;

impl InlineAgentLifecycle {
    pub(super) async fn progress(
        &self,
        lease: &LifecycleLease,
        phase: &str,
        status: &str,
        message: &str,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.operations
            .record_progress(lease, phase, status, message)
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
    }

    pub(super) async fn wait_for_agent_workspace(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        lease: &LifecycleLease,
        expected_workspace: Option<&layer2_core::WorkspaceId>,
    ) -> Result<layer2_core::WorkspaceId, AgentLifecycleProvisioningError> {
        let started = tokio::time::Instant::now();
        let remaining = self.operations.parent_ready_budget(lease).await.map_err(|_| {
            tracing::warn!(operation_id = %lease.id, "could not establish parent readiness budget");
            AgentLifecycleProvisioningError::Unavailable
        })?;
        use tokio::time::Instant;
        use AgentLifecycleProvisioningError::{ParentReadinessTimedOut, Unavailable};
        let deadline = started + remaining;
        let sandbox_ready = || {
            self.progress_pair(
                lease,
                ("sandbox_ready", "ready", "Agent Sandbox is ready"),
                (
                    "key_scope_ready",
                    "running",
                    "Configuring Agent key permissions",
                ),
            )
        };
        let key_ready = || {
            self.progress_pair(
                lease,
                (
                    "key_scope_ready",
                    "ready",
                    "Agent key permissions are ready",
                ),
                ("workspace_runtime", "running", "Preparing the workspace"),
            )
        };
        let (sandboxes, workspaces) = (&self.sandbox, &self.workspaces);
        let observe = || {
            readiness::observe(
                sandboxes,
                workspaces,
                caller,
                sandbox_id,
                expected_workspace,
            )
        };
        if !remaining.is_zero() {
            let claim_deadline = deadline.min(started + Duration::from_secs(180));
            let outcome = tokio::time::timeout_at(claim_deadline, async {
                let (mut sandbox_reported, mut key_reported) = (false, false);
                let fallback = tokio::sync::Notify::new();
                let readiness = self
                    .native_prepared
                    .as_ref()
                    .map(|store| store.agent_parent_ready.as_ref())
                    .unwrap_or(&fallback);
                loop {
                    // Register before authenticated reads; the hint supplies no state.
                    let changed = readiness.notified();
                    tokio::pin!(changed);
                    changed.as_mut().enable();
                    let observation = observe().await?;
                    let active = observation.sandbox.status == SandboxStatus::Active;
                    if !sandbox_reported && (observation.sandbox.runtime.is_some() || active) {
                        sandbox_ready().await?;
                        sandbox_reported = true;
                    }
                    if !key_reported && (observation.sandbox.credential.delivered || active) {
                        key_ready().await?;
                        key_reported = true;
                    }
                    if let Some(id) = observation.ready_workspace(workspaces, caller).await? {
                        return Ok(id);
                    }
                    tokio::select! {
                        _ = &mut changed => {},
                        _ = tokio::time::sleep(worker::readiness_delay(started)) => {},
                    }
                }
            })
            .await;
            match outcome {
                Ok(Err(Unavailable)) | Err(_) if Instant::now() >= deadline => {}
                Ok(result) => return result,
                Err(_) => return Err(Unavailable),
            }
        }

        let final_read = tokio::time::timeout(Duration::from_secs(2), async {
            observe().await?.ready_workspace(workspaces, caller).await
        })
        .await;
        match final_read {
            Ok(Ok(Some(id))) => {
                sandbox_ready().await?;
                key_ready().await?;
                Ok(id)
            }
            Ok(Err(error)) if !matches!(error, Unavailable) => Err(error),
            _ => Err(ParentReadinessTimedOut {
                operation_id: lease.id.clone(),
            }),
        }
    }

    pub(super) async fn progress_pair(
        &self,
        lease: &LifecycleLease,
        first: (&str, &str, &str),
        second: (&str, &str, &str),
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.operations
            .record_progress_many(lease, &[first, second])
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
    }
}

#[async_trait]
impl AgentLifecycleOperationReader for InlineAgentLifecycle {
    async fn cancel_unallocated(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError> {
        if !caller.authorization.allows(Capability::UseOwnSandboxes)
            || !caller.authorization.allows(Capability::CreateSandbox)
        {
            return Err(AgentLifecycleOperationReadError::Forbidden);
        }
        let record = self
            .operations
            .read_for_owner(&caller.subject, operation_id)
            .await
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?
            .ok_or(AgentLifecycleOperationReadError::NotFound)?;
        if record.creation_fence.is_none() {
            return Err(AgentLifecycleOperationReadError::Conflict("This creation predates durable creation evidence. Recover the original operation and confirm its allocation before releasing the reservation.".into()));
        }
        if !self.operations.creation_terminal_settlement_enabled() {
            return Err(AgentLifecycleOperationReadError::Unavailable);
        }
        if !self
            .operations
            .cancel_fenced_creation(&caller.subject, &record)
            .await
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?
        {
            return Err(AgentLifecycleOperationReadError::Conflict("Creation can no longer be cancelled before allocation. Read the exact creation outcome and settle any associated Sandbox through its lifecycle.".into()));
        }
        let settled = self
            .operations
            .read_for_owner(&caller.subject, operation_id)
            .await
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?
            .ok_or(AgentLifecycleOperationReadError::Unavailable)?;
        if settled.status != "failed" || settled.sandbox_id.is_some() || settled.agent_id.is_some()
        {
            return Err(AgentLifecycleOperationReadError::Unavailable);
        }
        settled
            .view()
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)
    }

    async fn read(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError> {
        let record = self
            .operations
            .read_for_owner(&caller.subject, operation_id)
            .await
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?
            .ok_or(AgentLifecycleOperationReadError::NotFound)?;
        let mut view = record
            .view()
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?;
        view.callback_url = callback_url(
            self.agent_records.as_ref(),
            &self.agent_page_origin,
            &record.id,
            record.agent_id.as_deref(),
        )
        .await;
        if record.status == "failed"
            && record.error.as_deref().is_some_and(|error| {
                error
                    == AgentLifecycleProvisioningError::Conflict(worker::PREPARATION_FAILED.into())
                        .to_string()
            })
        {
            view.error = self
                .preparation_failure_for(
                    caller,
                    record.agent_id.as_deref(),
                    record.updated_at.timestamp_millis(),
                )
                .await
                .map(|detail| AgentLifecycleProvisioningError::Conflict(detail).to_string())
                .or(view.error);
        }
        Ok(view)
    }
}

impl InlineAgentLifecycle {
    async fn preparation_failure_for(
        &self,
        caller: &Caller,
        agent_id: Option<&str>,
        operation_updated_ms: i64,
    ) -> Option<String> {
        let id = AgentId(agent_id?.into());
        let store = self.native_prepared.as_ref()?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let agent = self.agents.read(caller, &id).await.ok()?;
            let entry = store
                .agent_log_entry(&agent.id, agent.conversation.last_seq)
                .await
                .ok()??;
            preparation_diagnostic(&agent, &entry, operation_updated_ms)
        })
        .await
        .ok()
        .flatten()
    }
}

pub(crate) fn preparation_diagnostic(
    agent: &Agent,
    entry: &AgentLogEntry,
    operation_updated_ms: i64,
) -> Option<String> {
    let failure = agent.failure.as_ref()?;
    let occurred = layer2_core::seconds_from_rfc3339(&entry.appended_at)?;
    if agent.status != AgentStatus::Failed
        || agent.ready_at.is_some()
        || agent.id != entry.agent_id
        || agent.conversation.last_seq != entry.seq
        || entry.seq == 0
        || agent.updated_at != entry.appended_at
        || occurred > u64::try_from(operation_updated_ms).ok()? / 1000
    {
        return None;
    }
    if let Some((stage, recorded_failure)) = entry.kind.initial_preparation_failure() {
        if failure != recorded_failure {
            return None;
        }
        let category = match failure.class.as_str() {
            "agent_runtime_rejected" => "agent_runtime_rejected",
            "agent_runtime_unsupported" => "agent_runtime_unsupported",
            "agent_runtime_unavailable" => "agent_runtime_unavailable",
            "agent_runtime_contract_mismatch" => "agent_runtime_contract_mismatch",
            _ => "agent_preparation_failed",
        };
        return Some(format!(
            "{category}: Agent preparation failed while {}.",
            stage.action()
        ));
    }
    if !matches!(
        entry.kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }
    ) {
        return None;
    }
    let diagnostic = match failure.class.as_str() {
        "agent_startup_deadline" => {
            "agent_startup_deadline: The admitted Agent startup deadline elapsed."
        }
        "agent_startup_refused" => {
            "agent_startup_refused: The receiver refused the admitted Agent startup."
        }
        _ => return None,
    };
    Some(diagnostic.to_owned())
}

#[cfg(test)]
#[path = "agent_lifecycle_preparation_diagnostic_tests.rs"]
mod preparation_diagnostic_tests;

/// Missing or Deleted Agents yield null; observation errors leave the link unknown.
pub(super) async fn callback_url(
    store: &dyn layer2_core::sandbox::store::AgentStore,
    origin: &layer1_public::agent_page::AgentPageOrigin,
    operation_id: &str,
    agent_id: Option<&str>,
) -> Option<Option<String>> {
    let id = agent_id?;
    match store.get_agent(&AgentId(id.into())).await {
        Ok(agent) => Some(
            agent
                .filter(|agent| agent.status != layer2_core::sandbox::AgentStatus::Deleted)
                .and_then(|agent| origin.agent_url(agent.id.as_str())),
        ),
        Err(_) => {
            tracing::warn!(
                operation_id,
                agent_id = id,
                "could not observe lifecycle Agent page availability"
            );
            None
        }
    }
}

use axum::http::StatusCode;
use layer1_public::rest::AgentLifecycleFailure;
use layer2_core::StoreError;
use mongodb::bson::{spec::BinarySubtype, Binary, Bson};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct TerminalReceipt {
    status: i32,
    body: Binary,
}

impl TerminalReceipt {
    pub(crate) fn from_outcome(
        id: &str,
        agent_id: Option<&str>,
        error: Option<&str>,
        failure: Option<&AgentLifecycleFailure>,
        status_override: Option<StatusCode>,
    ) -> Result<Self, StoreError> {
        #[derive(Serialize)]
        struct Body<'a> {
            id: &'a str,
            status: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            agent_id: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            failure: Option<&'a AgentLifecycleFailure>,
        }
        let (state, status) = match (error, failure, agent_id) {
            (_, Some(AgentLifecycleFailure::SandboxLimitReached { .. }), _) => {
                ("failed", StatusCode::TOO_MANY_REQUESTS)
            }
            (Some(_), _, _) => ("failed", StatusCode::CONFLICT),
            (None, None, Some(_)) => ("ready", StatusCode::OK),
            (None, None, None) => {
                return Err(StoreError::Malformed(
                    "creation outcome is incomplete".into(),
                ));
            }
        };
        let bytes = serde_json::to_vec(&Body {
            id,
            status: state,
            agent_id,
            error,
            failure,
        })
        .map_err(|error| StoreError::Malformed(error.to_string()))?;
        Ok(Self {
            status: i32::from(status_override.unwrap_or(status).as_u16()),
            body: Binary {
                subtype: BinarySubtype::Generic,
                bytes,
            },
        })
    }

    pub(crate) fn into_parts(self) -> Result<(u16, Vec<u8>), StoreError> {
        let status = u16::try_from(self.status)
            .ok()
            .and_then(|code| StatusCode::from_u16(code).ok())
            .ok_or_else(|| StoreError::Malformed("invalid terminal creation HTTP status".into()))?;
        Ok((status.as_u16(), self.body.bytes))
    }

    pub(crate) fn into_bson(self) -> Result<Bson, StoreError> {
        mongodb::bson::serialize_to_bson(&self)
            .map_err(|error| StoreError::Malformed(error.to_string()))
    }
}

#[cfg(test)]
pub(super) mod parent_wait_fixture {
    use super::*;
    use mongodb::{
        bson::{doc, DateTime, Document},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client, Collection,
    };
    use tokio::{sync::mpsc, time};

    pub(crate) struct BudgetSample {
        pub now: DateTime,
        pub deadline: DateTime,
    }

    pub(crate) async fn client(uri: &str) -> (Client, mpsc::UnboundedReceiver<BudgetSample>) {
        let (send, receive) = mpsc::unbounded_channel();
        let mut options = ClientOptions::parse(uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Succeeded(event) = event else {
                return;
            };
            let Ok(row) = event.reply.get_document("value") else {
                return;
            };
            let (Ok(now), Ok(deadline)) = (
                row.get_datetime("authority_now"),
                row.get_datetime("parent_ready_deadline_at"),
            ) else {
                return;
            };
            send.send(BudgetSample {
                now: *now,
                deadline: *deadline,
            })
            .unwrap();
        }));
        (Client::with_options(options).unwrap(), receive)
    }

    pub(crate) async fn run_claim(
        service: &InlineAgentLifecycle,
        id: &str,
        receive: &mut mpsc::UnboundedReceiver<BudgetSample>,
        slice_seconds: u64,
    ) -> BudgetSample {
        let worker = service.run_worker(id);
        tokio::pin!(worker);
        let sample = tokio::select! {
            result = &mut worker => panic!("worker exited before measuring parent readiness: {result:?}"),
            sample = time::timeout(Duration::from_secs(5), receive.recv()) => sample.unwrap().unwrap(),
        };
        // Mongo server time does not advance with Tokio's test clock.
        time::pause();
        time::advance(Duration::from_secs(slice_seconds - 1)).await;
        time::resume();
        time::timeout(Duration::from_secs(3), worker)
            .await
            .expect("worker did not leave its parent wait at the claim deadline")
            .unwrap_or_else(|error| panic!("claim with a {slice_seconds}-second slice: {error}"));
        sample
    }

    pub(crate) async fn move_claim_clock(rows: &Collection<Document>, id: &str, elapsed: i64) {
        let result = rows
            .update_one(
                doc! { "_id": id, "status": "queued" },
                vec![doc! { "$set": {
                    "retry_at": "$$NOW",
                    "parent_ready_deadline_at": { "$add": ["$$NOW", 600_000_i64 - elapsed * 1000] }
                } }],
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
    }
    pub(crate) async fn submit(app: &axum::Router) -> (axum::http::StatusCode, axum::body::Bytes) {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let request = Request::post("/api/v1/agents")
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", "readiness-timeout")
            .body(Body::from(r#"{"name":"Recorded outcome"}"#))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, body)
    }
}
