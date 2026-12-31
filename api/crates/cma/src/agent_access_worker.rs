//! Restartable execution of an owner's approved Agent scope request.

use std::{sync::Arc, time::Duration};

use futures_util::future::BoxFuture;
use layer2_core::resource_access::CallerContext;
use layer2_core::sandbox::agent_access::{AgentAccessError, CATALOG_SLUG_COLLISION_CODE};
use layer2_core::sandbox::agent_access_catalog::RequestableCatalogSource;
use layer2_core::sandbox::agent_io::{
    AgentCommandService, CommandAuthorizationError, PersonalCommandAdmissionAuthority,
};
use layer2_core::sandbox::SandboxStatus;
use layer2_core::trigger_domain::{ServiceConnectionBroker, ServiceRequirementState};
use tokio::{sync::watch, task::JoinHandle};

use crate::auth::{persistence::SecretValue, AuthState};
use crate::store::agent_access_requests::{
    AgentAccessDecision, AgentAccessPhase as Phase, AgentAccessRecord,
};
use crate::store::MongoSandboxStore;

mod effects;
mod notification;
mod updating {
    use super::*;
    use cma_trigger::agent_access_update::{deliver, AccessUpdateRequest};
    use layer2_core::sandbox::{Agent, Sandbox};

    impl AgentAccessWorker {
        pub(super) async fn updated(
            &self,
            record: &AgentAccessRecord,
            agent: &Agent,
            sandbox: &Sandbox,
        ) -> Result<(), AgentAccessError> {
            deliver(
                AccessUpdateRequest {
                    hot_runtime: record.progress.hot_update.as_ref().map(|hot| &hot.runtime),
                    operation_fence: record.progress.sandbox_operation_fence,
                    scope_revision: record.expected_scope_revision,
                    generation_floor: record.progress.grant_generation_floor,
                    owner: record.requester.owner.as_str(),
                    services: record.approved_services(),
                    connection: record.approved_connection(),
                    agent: record.requester.agent_id.as_str(),
                    conversation: &record.requester.conversation,
                },
                agent,
                sandbox,
                record.lease.as_ref(),
                async |delivery| {
                    let mut progress = record.progress.clone();
                    progress.delivered_credential = delivery.credential.cloned();
                    progress.delivered_runtime = delivery.runtime.cloned();
                    self.store
                        .advance_access_request(
                            delivery.lease, Phase::Updating, Phase::Notifying, progress,
                        )
                        .await?;
                    Ok(())
                },
            )
            .await
        }
    }
}
mod waiting_quiet {
    use super::*;
    use std::future::Future;

    // formal: no decision — Supply the retained lease, observed status and the existing Mongo grant.
    pub(super) async fn schedule(
        store: &MongoSandboxStore,
        record: &AgentAccessRecord,
        sandbox: &layer2_core::sandbox::Sandbox,
        connections_ready: impl Future<Output = Result<bool, AgentAccessError>>,
    ) -> Result<(), AgentAccessError> {
        cma_trigger::waiting_quiet::schedule(
            record.lease.as_ref(),
            sandbox.status,
            connections_ready,
            async |lease| store.grant_live_access_request_services(lease).await,
        )
        .await
    }

    #[cfg(test)]
    mod tests;
}

pub(crate) struct AgentAccessWorker {
    store: Arc<MongoSandboxStore>,
    auth: Arc<AuthState>,
    broker: Arc<dyn ServiceConnectionBroker>,
    connection_broker: Option<Arc<crate::trigger::CmaServiceConnectionBroker>>,
    github_runtime: Option<Arc<dyn layer3_adapter::SandboxAdapter>>,
    commands: Arc<AgentCommandService>,
    holder: String,
}

impl AgentAccessWorker {
    pub(crate) fn new(
        store: Arc<MongoSandboxStore>,
        auth: Arc<AuthState>,
        broker: Arc<dyn ServiceConnectionBroker>,
        commands: Arc<AgentCommandService>,
        holder: String,
    ) -> Self {
        Self {
            store,
            auth,
            broker,
            connection_broker: None,
            github_runtime: None,
            commands,
            holder,
        }
    }

    pub(crate) fn with_github_approval(
        mut self,
        broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
        runtime: Arc<dyn layer3_adapter::SandboxAdapter>,
    ) -> Self {
        self.connection_broker = Some(broker);
        self.github_runtime = Some(runtime);
        self
    }

    pub(crate) fn spawn(self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let admitted = tokio::select! {
                    biased;
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() { break; }
                        continue;
                    }
                    _ = self.store.access_admitted.notified() => true,
                    _ = interval.tick() => {
                        if *shutdown.borrow() { break; }
                        false
                    }
                };
                // Drain bounded immediately ready durable phases; pending
                // owner connections release their lease for other work.
                if self.tick(&shutdown).await.is_err() {
                    if admitted {
                        tracing::warn!("Agent access admitted work will retry");
                    } else {
                        tracing::warn!("Agent access workflow will retry a durable request");
                    }
                }
            }
        })
    }

    async fn tick(&self, shutdown: &watch::Receiver<bool>) -> Result<(), AgentAccessError> {
        if *shutdown.borrow() {
            return Ok(());
        }
        let Some(record) = self.claim(shutdown).await? else {
            return Ok(());
        };
        self.process_claim(record, shutdown).await
    }

    async fn process_claim_until(
        &self,
        mut record: AgentAccessRecord,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), AgentAccessError> {
        let lease = record.lease.clone().ok_or(AgentAccessError::Conflict)?;
        for _ in 0..12 {
            // Leave the durable phase and expiring token for the next worker.
            if *shutdown.borrow() {
                return Ok(());
            }
            // Every effect has its own finite timeout; renew while waiting on IO.
            // Lost leases stop this attempt without borrowing another claim.
            let result = {
                let work = tokio::time::timeout(Duration::from_secs(60), self.phase(&record));
                tokio::pin!(work);
                let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
                heartbeat.tick().await;
                loop {
                    tokio::select! {
                        biased;
                        _ = crate::shutdown::signalled(shutdown.clone()) => return Ok(()),
                        result = &mut work => break result.unwrap_or(Err(AgentAccessError::Unavailable)),
                        _ = heartbeat.tick() => {
                            let started = tokio::time::Instant::now();
                            tracing::debug!(target: "cma_worker_transactions", worker = "agent_access", phase = "renewal", "transaction phase entered");
                            let renewed = self.store.renew_access_lease(&lease).await;
                            tracing::debug!(target: "cma_worker_transactions", worker = "agent_access", phase = "renewal",
                                elapsed_ms = started.elapsed().as_millis(), "transaction phase completed");
                            renewed?;
                        }
                    }
                }
            };
            if *shutdown.borrow() {
                return Ok(());
            }
            if result.is_ok() {
                let Some(current) = self.store.agent_access_request(&record.id).await? else {
                    return Err(AgentAccessError::NotFound);
                };
                if current.phase.terminal() {
                    self.store.access_admitted.notify_one();
                    return Ok(());
                }
                if current
                    .lease
                    .as_ref()
                    .is_none_or(|value| value.token != lease.token)
                {
                    return Err(AgentAccessError::Conflict);
                }
                if current.phase != record.phase || current.progress != record.progress {
                    record = current;
                    continue;
                }
            }
            if *shutdown.borrow() {
                return Ok(());
            }
            match result {
                Ok(()) | Err(AgentAccessError::Conflict | AgentAccessError::Unavailable) => {
                    let delay = if matches!(record.phase, Phase::Updating | Phase::Notifying) {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(2)
                    };
                    match self.store.release_access_request(&lease, delay).await {
                        Ok(()) => {
                            self.store.access_admitted.notify_one();
                            if delay < Duration::from_secs(1) {
                                let wake = self.store.access_admitted.clone();
                                tokio::spawn(async move {
                                    tokio::time::sleep(delay).await;
                                    wake.notify_one();
                                });
                            }
                            return Ok(());
                        }
                        Err(AgentAccessError::Conflict) => return Ok(()),
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => {
                    let code = match error {
                        AgentAccessError::Forbidden | AgentAccessError::OwnerAuthorityRequired => {
                            "owner_authority_revoked"
                        }
                        AgentAccessError::ServiceConnectionRequired => {
                            "service_connection_required"
                        }
                        AgentAccessError::CatalogUnlisted | AgentAccessError::CatalogChanged => {
                            "requested_service_listing_changed"
                        }
                        AgentAccessError::CatalogSlugCollision => CATALOG_SLUG_COLLISION_CODE,
                        AgentAccessError::NotFound => "agent_identity_changed",
                        _ => "access_update_cannot_continue",
                    };
                    self.store.fail_access_request(&lease, code).await?;
                    self.store.access_admitted.notify_one();
                    return Ok(());
                }
            }
        }
        self.store
            .release_access_request(&lease, Duration::ZERO)
            .await?;
        self.store.access_admitted.notify_one();
        Ok(())
    }

    // Construct the large futures outside the worker's polling frame.
    fn claim<'a>(
        &'a self,
        shutdown: &'a watch::Receiver<bool>,
    ) -> BoxFuture<'a, Result<Option<AgentAccessRecord>, AgentAccessError>> {
        Box::pin(
            self.store
                .claim_access_request_until(&self.holder, Some(shutdown)),
        )
    }

    fn process_claim<'a>(
        &'a self,
        record: AgentAccessRecord,
        shutdown: &'a watch::Receiver<bool>,
    ) -> BoxFuture<'a, Result<(), AgentAccessError>> {
        Box::pin(self.process_claim_until(record, shutdown))
    }

    fn phase<'a>(
        &'a self,
        record: &'a AgentAccessRecord,
    ) -> BoxFuture<'a, Result<(), AgentAccessError>> {
        Box::pin(self.step(record))
    }

    async fn authority(
        &self,
        record: &AgentAccessRecord,
    ) -> Result<(CallerContext, SecretValue), AgentAccessError> {
        let Some(AgentAccessDecision::Approved { authorization, .. }) = &record.decision else {
            return Err(AgentAccessError::Forbidden);
        };
        self.auth
            .retained_owner_service_authority(&record.requester.owner, authorization)
            .await
            .map_err(|error| match error {
                CommandAuthorizationError::Unavailable => AgentAccessError::Unavailable,
                _ => AgentAccessError::Forbidden,
            })
    }

    async fn connections_ready(
        &self,
        record: &AgentAccessRecord,
    ) -> Result<bool, AgentAccessError> {
        let bindings = record.catalog_bindings.as_deref().unwrap_or_default();
        let catalog = if bindings.is_empty() {
            None
        } else {
            let broker = self
                .connection_broker
                .as_ref()
                .ok_or(AgentAccessError::Unavailable)?;
            let catalog = broker
                .requestable_catalog(&record.requester.owner, None)
                .await?;
            catalog.verify_bindings(bindings)?;
            Some(catalog)
        };
        let services = record.approved_services()?;
        let unselected_services;
        let services = if let Some(connection) = record.approved_connection() {
            let broker = self
                .connection_broker
                .as_ref()
                .ok_or(AgentAccessError::Unavailable)?;
            let (_, credential) = self.authority(record).await?;
            broker
                .verify_github_repo_token(&credential, &connection.connection_id)
                .await
                .map_err(crate::agent_access::github_proof_error)?;
            unselected_services = services
                .iter()
                .filter(|service| *service != &connection.service)
                .cloned()
                .collect::<Vec<_>>();
            unselected_services.as_slice()
        } else {
            services
        };
        let connection_checks;
        let services = if let Some(catalog) = catalog {
            let Some(checks) = catalog.connection_checks(bindings, services) else {
                return Ok(false);
            };
            connection_checks = checks;
            connection_checks.as_slice()
        } else {
            services
        };
        if services.is_empty() {
            return Ok(true);
        }
        if matches!(&record.decision, Some(AgentAccessDecision::Approved { authorization, .. }) if authorization.authority_id.starts_with("owner-api:"))
        {
            let (context, credential) = self.authority(record).await?;
            self.auth
                .confirm_owner_service_scope(
                    &context,
                    credential.expose(),
                    &services.iter().map(ToString::to_string).collect::<Vec<_>>(),
                )
                .await?;
            return Ok(true);
        }
        let requirements = tokio::time::timeout(
            Duration::from_secs(20),
            self.broker.requirements(&record.requester.owner, services),
        )
        .await
        .map_err(|_| AgentAccessError::Unavailable)?
        .map_err(|_| AgentAccessError::Unavailable)?;
        // Validate the full set, including duplicates/omissions; a hosted popup
        // callback or a successful browser close is never connection evidence.
        let ready = requirements.len() == services.len()
            && services.iter().all(|service| {
                requirements
                    .iter()
                    .filter(|row| &row.service == service)
                    .count()
                    == 1
                    && requirements.iter().any(|row| {
                        &row.service == service && row.state == ServiceRequirementState::Satisfied
                    })
            });
        self.authority(record).await?;
        Ok(ready)
    }

    async fn step(&self, record: &AgentAccessRecord) -> Result<(), AgentAccessError> {
        let lease = record.lease.as_ref().ok_or(AgentAccessError::Conflict)?;
        let age = layer2_core::seconds_from_rfc3339(&record.created_at)
            .and_then(|created| {
                layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339())
                    .map(|now| now.saturating_sub(created))
            })
            .ok_or(AgentAccessError::Invalid)?;
        if matches!(
            record.phase,
            Phase::Pending | Phase::Connecting | Phase::WaitingQuiet
        ) && age >= 86400
        {
            self.store
                .fail_access_request(lease, "access_request_expired")
                .await?;
            return Ok(());
        }
        if record.phase == Phase::Pending {
            return Ok(());
        }
        let (context, credential) = self.authority(record).await?;
        let (agent, sandbox) = self.store.verify_access_request_lineage(record).await?;
        match record.phase {
            Phase::Connecting => {
                if self.connections_ready(record).await? {
                    if sandbox.status == SandboxStatus::Active {
                        waiting_quiet::schedule(
                            &self.store,
                            record,
                            &sandbox,
                            self.github_runtime_ready(record, &sandbox),
                        )
                        .await?;
                    } else {
                        self.advance(record, Phase::WaitingQuiet).await?;
                    }
                }
            }
            Phase::WaitingQuiet => {
                waiting_quiet::schedule(&self.store, record, &sandbox, async {
                    Ok(self.connections_ready(record).await?
                        && self.github_runtime_ready(record, &sandbox).await?)
                })
                .await?;
            }
            Phase::Updating => self.updated(record, &agent, &sandbox).await?,
            Phase::Pausing => self.paused(record, &sandbox).await?,
            Phase::Granting => self.grant(record, &sandbox).await?,
            Phase::Reviving => self.revive(record, &sandbox).await?,
            Phase::Notifying => {
                self.notify(record, &context, credential.expose(), &agent, &sandbox)
                    .await?
            }
            Phase::Pending | Phase::Succeeded | Phase::Denied | Phase::Failed => {}
        }
        Ok(())
    }

    async fn github_runtime_ready(
        &self,
        record: &AgentAccessRecord,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<bool, AgentAccessError> {
        if record.approved_connection().is_none() {
            return Ok(true);
        }
        let runtime = self
            .github_runtime
            .as_ref()
            .ok_or(AgentAccessError::Unavailable)?;
        let binding = sandbox.runtime.as_ref().ok_or(AgentAccessError::Conflict)?;
        let handle = layer3_adapter::RuntimeHandle::new(&binding.runtime_id);
        let status = tokio::time::timeout(Duration::from_secs(5), runtime.runtime_status(&handle))
            .await
            .map_err(|_| AgentAccessError::Unavailable)?
            .map_err(|_| AgentAccessError::Unavailable)?;
        Ok(status.exact_github_credential_route
            && status.credential_ready
            && sandbox.runtime_process_matches(&status).unwrap_or(false))
    }

    async fn advance(
        &self,
        record: &AgentAccessRecord,
        next: Phase,
    ) -> Result<(), AgentAccessError> {
        self.store
            .advance_access_request(
                record.lease.as_ref().ok_or(AgentAccessError::Conflict)?,
                record.phase,
                next,
                record.progress.clone(),
            )
            .await?;
        Ok(())
    }
}
