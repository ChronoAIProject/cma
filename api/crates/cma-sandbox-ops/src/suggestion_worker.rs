//! Recheck scoped suggestion authority before provider dispatch.

use cma_auth::SecretValue;
use futures_util::future::BoxFuture;
use layer2_core::{
    budget::{RequestBudget, RequestScope},
    sandbox::{
        store::AgentLifecycleStore,
        suggestions::*,
        task_experience::{TaskExperiencePolicy, TaskExperienceWriter},
        Sandbox,
    },
    seconds_from_rfc3339, SandboxId,
};
use layer3_adapter::provider::ProviderEndpoint;
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use crate::{
    credential_material::{credential_authority_identity, CredentialError, CredentialMaterial},
    credential_material_rules::credential_authority_identity_matches,
    model_request_budget::RequestBudgetContext,
    suggestion_worker_rules::*,
    suggestions::HttpSuggestionGenerator,
};

pub struct TitleProxy {
    pub endpoint: ProviderEndpoint,
    pub authorization: Option<SecretValue>,
}

type MaterialReader = dyn Fn(SandboxId, u64) -> BoxFuture<'static, Result<Option<CredentialMaterial>, CredentialError>>
    + Send
    + Sync;

type EndpointReader =
    dyn for<'a> Fn(&'a Sandbox) -> BoxFuture<'a, Option<TitleProxy>> + Send + Sync;

pub struct SuggestionWorker {
    service: Arc<SuggestionGenerationService>,
    store: Arc<dyn AgentLifecycleStore>,
    suggestions: Arc<dyn SuggestionStore>,
    material: Box<MaterialReader>,
    endpoint: Box<EndpointReader>,
    model: String,
    writer_policy: Arc<TaskExperiencePolicy>,
    request_budget: Option<Arc<dyn RequestBudget>>,
}

impl SuggestionWorker {
    // formal: no decision — Bind the original stores, scoped credential lookup, runtime, policy and optional budget.
    pub fn new(
        store: Arc<dyn AgentLifecycleStore>,
        suggestions: Arc<dyn SuggestionStore>,
        material: impl Fn(
                SandboxId,
                u64,
            )
                -> BoxFuture<'static, Result<Option<CredentialMaterial>, CredentialError>>
            + Send
            + Sync
            + 'static,
        endpoint: impl for<'a> Fn(&'a Sandbox) -> BoxFuture<'a, Option<TitleProxy>>
            + Send
            + Sync
            + 'static,
        model: String,
        writer_policy: Arc<TaskExperiencePolicy>,
        request_budget: Option<Arc<dyn RequestBudget>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            service: SuggestionGenerationService::new(suggestions.clone()),
            suggestions,
            writer_policy,
            store,
            material: Box::new(material),
            endpoint: Box::new(endpoint),
            model,
            request_budget,
        })
    }

    // formal: blocked — Read writer policy and original Agent and Sandbox, then apply the exact owner, digest and runtime rules in the original order. | AgentLifecycleStore, TaskExperiencePolicy and authority_digest | suggestion_owner_scope, suggestion_value_matches, suggestion_runtime_authorized, suggestion_credential_authorized | authority_change_during_reservation_refuses_dispatch_and_retains_the_hold
    async fn authority(&self, work: &SuggestionWork) -> Option<Sandbox> {
        if !self
            .writer_policy
            .allows_writer(&work.owner, TaskExperienceWriter::Suggestions)
        {
            return None;
        }
        let agent = self.store.get_agent(&work.agent_id).await.ok()??;
        let sandbox = self.store.get_sandbox(&agent.sandbox_id).await.ok()??;
        if !suggestion_owner_scope(
            agent.owner.as_str(),
            work.owner.as_str(),
            sandbox.owner.as_str(),
        ) || !suggestion_value_matches(&authority_digest(&agent, &sandbox), &work.authority)
            || !suggestion_runtime_authorized(
                sandbox.status,
                sandbox.profile.content.model_access,
                sandbox.in_flight_operation().is_some(),
                sandbox
                    .runtime
                    .as_ref()
                    .and_then(|binding| binding.provision_generation),
                agent.conversation.runtime_generation,
            )
            || !suggestion_credential_authorized(
                sandbox.credential.validate(),
                sandbox.credential.delivered,
                sandbox.credential.service_access_generation_floor(),
                sandbox
                    .credential
                    .current
                    .as_ref()
                    .map(|current| current.generation),
            )
        {
            return None;
        }
        Some(sandbox)
    }

    // formal: blocked — Sample the clock, apply the exact expiry check and read the same scoped material before comparing its identity. | SystemTime and credential reader | suggestion_expiry_permits, suggestion_value_matches, credential_authority_identity_matches | missing_or_replaced_custody_during_reservation_refuses_dispatch
    async fn material(&self, work: &SuggestionWork) -> Option<(Sandbox, CredentialMaterial)> {
        let sandbox = self.authority(work).await?;
        let authority = sandbox.credential.current.as_ref()?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_secs();
        if !suggestion_expiry_permits(
            seconds_from_rfc3339(&authority.expires_at),
            now,
            GENERATION_TIMEOUT_SECONDS,
        ) {
            return None;
        }
        let material = (self.material)(sandbox.id.clone(), authority.generation)
            .await
            .ok()??;
        if !suggestion_value_matches(material.sandbox_id.as_str(), sandbox.id.as_str())
            || !suggestion_value_matches(material.owner.as_str(), sandbox.owner.as_str())
            || !credential_authority_identity_matches(
                credential_authority_identity(&material.authority),
                credential_authority_identity(authority),
            )
        {
            return None;
        }
        Some((sandbox, material))
    }

    // formal: blocked — Observe the original suggestion read and qualify its actual status tag. | SuggestionStore | suggestion_running | only_running_work_dispatches_after_the_second_store_read
    async fn running(&self, work: &SuggestionWork) -> bool {
        let observed = self
            .suggestions
            .read_suggestions(&work.owner, &work.agent_id, work.scope)
            .await
            .ok()
            .map(|current| match current.status {
                status @ (SuggestionStatus::Pending
                | SuggestionStatus::Running
                | SuggestionStatus::Ready
                | SuggestionStatus::Empty
                | SuggestionStatus::Failed
                | SuggestionStatus::Expired
                | SuggestionStatus::Unavailable) => status as u8,
            });
        suggestion_running(observed, SuggestionStatus::Running as u8)
    }

    // formal: blocked — Poll the original interval, shutdown and completion, with the exact concurrency cap. | tokio::select, JoinSet and interval | suggestion_slot_available, suggestion_tick_succeeded | suggestion_worker::scheduler_caps_in_flight_claims_and_drains_on_shutdown
    pub fn spawn(
        self: Arc<Self>,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    changed = shutdown.changed() => { if changed.is_err() || *shutdown.borrow() { break; } }
                    _ = tick.tick(), if suggestion_slot_available(tasks.len()) => {
                        let worker = self.clone();
                        tasks.spawn(async move {
                            let result = tokio::time::timeout(
                                Duration::from_secs(80),
                                worker.service.run_next(worker.as_ref()),
                            ).await.ok();
                            if !suggestion_tick_succeeded(&result) {
                                tracing::warn!("contextual suggestion work could not be confirmed");
                            }
                        });
                    }
                    _ = tasks.join_next(), if !tasks.is_empty() => {}
                }
            }
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        })
    }
}

#[async_trait::async_trait]
impl SuggestionGenerator for SuggestionWorker {
    // formal: blocked — Await the original material, endpoint, policy, budget, readback and dispatch in order. | SuggestionGenerator, credential reader and HTTP | suggestion_value_matches | unchanged_authority_dispatches_once_and_settles_the_reserved_request
    async fn generate(
        &self,
        work: &SuggestionWork,
    ) -> Result<SuggestionGeneration, SuggestionFailure> {
        let refused = || SuggestionFailure::Unavailable;
        let (sandbox, material) = self.material(work).await.ok_or_else(refused)?;
        let endpoint = (self.endpoint)(&sandbox).await.ok_or_else(refused)?;
        self.authority(work).await.ok_or_else(refused)?;
        if !self.running(work).await {
            return Err(refused());
        }
        let mut generator = HttpSuggestionGenerator::new(
            &endpoint.endpoint.endpoint,
            &self.model,
            material.value.clone(),
            endpoint.authorization,
        )
        .ok_or_else(refused)?;
        if let Some(budget) = &self.request_budget {
            generator = generator.with_request_budget(RequestBudgetContext {
                budget: budget.clone(),
                scope: RequestScope {
                    agent_id: work.agent_id.clone(),
                    turn_sequence: work.scope.turn_sequence,
                    request_id: format!("suggestion:{}", work.id),
                },
            });
        }
        let prepared = generator.prepare(work).await?;
        let (_, current) = self.material(work).await.ok_or_else(refused)?;
        if !suggestion_value_matches(current.value.expose(), material.value.expose())
            || !self.running(work).await
        {
            return Err(refused());
        }
        self.authority(work).await.ok_or_else(refused)?;
        prepared.dispatch().await
    }
}
