//! Short-lived capability observations; every request owns its authorization.
use crate::{
    environment_rules::{
        CacheObservation, environment_background, environment_observation, environment_retry,
        environment_snapshot,
    },
    environment_service::AgentEnvironmentService,
};
use layer2_core::sandbox::agent_environment::{EnvironmentAvailability, EnvironmentFeature};
use layer2_core::{
    AgentId, SubjectId,
    resource_access::{AuthorizedResource, ResourceCapability},
    sandbox::{SandboxStatus, agent_filesystem::AgentFileError},
};
use moka::sync::Cache;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::sync::{OnceCell, Semaphore};

#[derive(Default)]
struct Entry {
    started: AtomicBool,
    browser: OnceCell<EnvironmentFeature>,
    control: OnceCell<EnvironmentFeature>,
}
struct Running(Arc<Entry>);
impl Drop for Running {
    // formal: no decision — Release the original claim when the probe ends.
    fn drop(&mut self) {
        self.0.started.store(false, Ordering::Release);
    }
}
pub(crate) struct ObservationCache {
    values: Cache<[u8; 32], Arc<Entry>>,
    permits: Arc<Semaphore>,
}
impl ObservationCache {
    // formal: no decision — Construct the original bounded cache and permit pool.
    pub fn new() -> Self {
        Self {
            values: Cache::builder()
                .max_capacity(256)
                .time_to_live(Duration::from_secs(5))
                .build(),
            permits: Arc::new(Semaphore::new(16)),
        }
    }
}
// formal: no decision — Carry the fixed pending observation.
fn pending() -> EnvironmentFeature {
    EnvironmentFeature {
        state: EnvironmentAvailability::TemporarilyUnavailable,
        reason: "observation_pending",
        scope: "agent_browser",
        writable: false,
    }
}

impl AgentEnvironmentService {
    // formal: core — Preserve the observation entry, winning claim and original revalidation before publication. | crate::environment_rules::environment_observation
    pub(crate) async fn environment_features(
        self: &Arc<Self>,
        authorized: Arc<AuthorizedResource>,
        agent_id: &AgentId,
        subject: &SubjectId,
    ) -> Result<(EnvironmentFeature, EnvironmentFeature, bool), AgentFileError> {
        let cache = self
            .environment_cache
            .as_ref()
            .expect("enabled environment observations");
        let sandbox = &authorized.snapshot.lineage.sandbox;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(AgentFileError::NotFound)?;
        let effects = self.files.browser_effects();
        let adapter = effects.runtime().is_some();
        let history = adapter && authorized.decision.allows(ResourceCapability::ViewHistory);
        if !environment_background(adapter, history, sandbox.status == SandboxStatus::Active) {
            let browser = self
                .browser()
                .browser_feature(&authorized, agent_id)
                .await?;
            let control = self
                .browser()
                .browser_control_feature(&authorized, agent_id, &browser)
                .await?;
            self.environment_release(&authorized, agent_id).await?;
            return Ok((browser, control, false));
        }
        let permissions: Vec<_> = authorized.decision.capabilities().collect();
        let authority = (
            &authorized.snapshot.policy,
            &authorized.decision.share_revisions,
            &permissions,
            authorized
                .binding_authority()
                .map(|held| (&held.binding, &held.conversation)),
        );
        let parents = (
            &authorized.snapshot.lineage.workspace,
            &authorized.snapshot.lineage.worktree,
        );
        // Cache neither a credential nor an authorization decision. Scope this
        // advisory observation to current policy, caller and runtime identity.
        let bytes = serde_json::to_vec(&(
            subject,
            agent_id,
            &agent.created_at,
            &sandbox.id,
            &sandbox.created_at,
            &sandbox.owner,
            &sandbox.runtime,
            &sandbox.lifecycle.home,
            &sandbox.status,
            &sandbox.credential,
            authority,
            parents,
        ))
        .map_err(|_| AgentFileError::Unavailable);
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                self.environment_release(&authorized, agent_id).await?;
                return Err(error);
            }
        };
        let key: [u8; 32] = Sha256::digest(bytes).into();
        let cell = cache.values.get_with(key, || Arc::new(Entry::default()));
        let observed_control = cell.control.get().cloned();
        let observed_browser = cell.browser.get().cloned();
        let observed = observed_control.is_some();
        let claim = environment_observation(observed, None, None);
        let claim = if claim == CacheObservation::Claim {
            let won = cell
                .started
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok();
            environment_observation(observed, Some(won), None)
        } else {
            claim
        };
        if claim == CacheObservation::ReadCapacity {
            let running = Running(cell.clone());
            let permit = cache.permits.clone().try_acquire_owned().ok();
            if environment_observation(observed, Some(true), Some(permit.is_some()))
                == CacheObservation::Start
            {
                let permit = permit.expect("start requires owned observation capacity");
                let service = self.clone();
                let held = authorized.clone();
                let id = agent_id.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let started = tokio::time::Instant::now();
                    metrics::counter!("cma_agent_environment_observations_total", "outcome" => "started").increment(1);
                    let _running = running;
                    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                    for cap in [
                        ResourceCapability::ViewDetails,
                        ResourceCapability::ViewHistory,
                        ResourceCapability::ManageSharing,
                    ] {
                        if let Some(expires) = held.decision.revalidation_deadline(cap) {
                            deadline = deadline.min(expires);
                        }
                    }
                    let result = tokio::time::timeout_at(deadline, async {
                        // Browser viewing can proceed while control is still being checked.
                        let browser = cell
                            .browser
                            .get_or_try_init(|| async {
                                service.browser().browser_feature(&held, &id).await
                            })
                            .await?;
                        let control = service
                            .browser()
                            .browser_control_feature(&held, &id, browser)
                            .await?;
                        service.environment_release(&held, &id).await?;
                        Ok::<_, AgentFileError>(control)
                    })
                    .await;
                    let outcome = match result {
                        Ok(Ok(value)) => {
                            // The entry owns this generation. Evicted/replaced
                            // entries are never reinserted by a late completion.
                            if cell.control.set(value).is_ok() {
                                "observed"
                            } else {
                                "superseded"
                            }
                        }
                        Ok(Err(_)) => "refused",
                        Err(_) => "timeout",
                    };
                    metrics::counter!("cma_agent_environment_observations_total", "outcome" => outcome).increment(1);
                    metrics::histogram!("cma_agent_environment_observation_seconds", "outcome" => outcome).record(started.elapsed().as_secs_f64());
                    tracing::debug!(outcome, "Agent environment observation finished");
                });
            } else {
                metrics::counter!("cma_agent_environment_observations_total", "outcome" => "capacity").increment(1);
            }
        }
        self.environment_release(&authorized, agent_id).await?;
        let outcome = if observed_control.is_some() {
            "hit"
        } else {
            "pending"
        };
        metrics::counter!("cma_agent_environment_observations_total", "outcome" => outcome)
            .increment(1);
        tracing::debug!(outcome, "Agent environment observation read");
        let browser = observed_browser.unwrap_or_else(pending);
        let control = observed_control.unwrap_or_else(|| {
            if authorized
                .decision
                .allows(ResourceCapability::ManageSharing)
            {
                pending()
            } else {
                EnvironmentFeature {
                    state: EnvironmentAvailability::Forbidden,
                    reason: "browser_owner_required",
                    scope: "agent_browser",
                    writable: false,
                }
            }
        });
        let retry = environment_retry(
            matches!(
                browser.state,
                EnvironmentAvailability::TemporarilyUnavailable
            ),
            matches!(
                control.state,
                EnvironmentAvailability::TemporarilyUnavailable
            ),
        );
        Ok((browser, control, retry))
    }

    // formal: core — Revalidate the exact original runtime, home, credential and Agent before returning the observation. | crate::environment_rules::environment_snapshot
    async fn environment_release(
        &self,
        authorized: &AuthorizedResource,
        id: &AgentId,
    ) -> Result<(), AgentFileError> {
        let current = self
            .files
            .browser_effects()
            .current_environment(authorized, id)
            .await?;
        let before = &authorized.snapshot.lineage;
        let after = &current.lineage;
        if !environment_snapshot(
            after.sandbox.runtime == before.sandbox.runtime,
            after.sandbox.lifecycle.home == before.sandbox.lifecycle.home,
            after.sandbox.status == before.sandbox.status,
            after.sandbox.credential == before.sandbox.credential,
            after
                .agent
                .as_ref()
                .map(|agent| (&agent.id, &agent.created_at))
                == before
                    .agent
                    .as_ref()
                    .map(|agent| (&agent.id, &agent.created_at)),
        ) {
            return Err(AgentFileError::Conflict);
        }
        Ok(())
    }
}
