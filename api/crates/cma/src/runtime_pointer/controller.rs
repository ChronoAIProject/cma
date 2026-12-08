//! The resolver observes and verifies registry state. Mongo decides what can serve.
use std::sync::Arc;
use std::time::Duration;

use layer2_core::released_runtime::{CandidateState, PromotionEvidence, ReleasedLaneRecord};
use layer2_core::sandbox::SandboxStoreError;

use super::*;
use crate::store::{
    agent_ownership::{admission::store_deadline, MongoAgentOwnership},
    agent_worker_transaction::startup_transaction::WRITE_CONFLICT,
    contention_backoff,
    released_runtimes::{BootWriter, FenceOutcome, ResolverLease, StoreReleasedRuntime},
    start_transaction,
    transaction_terminal::{with_member_permit, GuardedTerminal as _},
    TRANSACTION_ATTEMPTS,
};

mod boot;

/// Publishes verified registry pointers into the released-runtime authority.
/// Warm Pool v2 prepares capacity for whichever image that authority names.
pub(crate) struct RuntimePointerController {
    pub(crate) release: Arc<StoreReleasedRuntime>,
    pointer: Option<Arc<dyn RuntimePointerSource>>,
    writer: BootWriter,
    cutover_epoch: Option<uuid::Uuid>,
    ownership: Option<Arc<MongoAgentOwnership>>,
}

impl RuntimePointerController {
    pub(crate) fn compose(
        config: &crate::config::Config,
        stores: &crate::store::MongoStores,
    ) -> Result<Option<Arc<Self>>, String> {
        let Some(release) = &stores.runtime_pointer else {
            return Ok(None);
        };
        let pointer = config
            .runtime
            .runtime_pointer
            .as_ref()
            .filter(|config| config.can_follow())
            .cloned()
            .map(RegistryRuntimePointers::new)
            .transpose()
            .map_err(|error| error.to_string())?
            .map(|source| Arc::new(source) as Arc<dyn RuntimePointerSource>);
        let incarnation = stores
            .sandbox_model
            .agent_manager_instance()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .ok_or("runtime pointer requires Agent Manager replica ownership")?;
        let pod_uid = std::env::var("CHRONO_AM_POD_UID")
            .ok()
            .and_then(|id| uuid::Uuid::parse_str(&id).ok())
            .ok_or("runtime pointer requires CHRONO_AM_POD_UID")?;
        let build_digest = std::env::var("CHRONO_AM_BUILD_DIGEST")
            .ok()
            .filter(|digest| super::registry::valid_digest(digest))
            .ok_or("runtime pointer requires a sha256 CHRONO_AM_BUILD_DIGEST")?;
        let cutover_epoch = config
            .runtime
            .runtime_pointer
            .as_ref()
            .and_then(|config| config.cutover_epoch());
        Ok(Some(Arc::new(
            Self::new(
                release.clone(),
                pointer,
                BootWriter {
                    incarnation,
                    pod_uid,
                    build_digest,
                },
                cutover_epoch,
            )
            .with_ownership(stores.sandbox_model.agent_ownership.clone()),
        )))
    }

    pub(crate) fn following_configured(&self) -> bool {
        self.pointer.is_some()
    }

    pub(crate) fn new(
        release: Arc<StoreReleasedRuntime>,
        pointer: Option<Arc<dyn RuntimePointerSource>>,
        writer: BootWriter,
        cutover_epoch: Option<uuid::Uuid>,
    ) -> Self {
        Self {
            release,
            pointer,
            writer,
            cutover_epoch,
            ownership: None,
        }
    }

    pub(crate) fn with_ownership(mut self, ownership: Option<Arc<MongoAgentOwnership>>) -> Self {
        self.ownership = ownership;
        self
    }

    pub(crate) fn spawn(
        self: Arc<Self>,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    _ = crate::shutdown::signalled(shutdown.clone()) => break,
                    _ = tick.tick() => {
                        for lane in [ReleasedLane::Agent, ReleasedLane::Machine] {
                            let outcome = tokio::select! {
                                biased;
                                _ = crate::shutdown::signalled(shutdown.clone()) => return,
                                outcome = self.reconcile_once(lane) => outcome,
                            };
                            if let Err(error) = outcome {
                                match error {
                                    SandboxStoreError::Conflict => tracing::debug!(?lane, "runtime pointer decision deferred"),
                                    _ => tracing::warn!(?lane, %error, "runtime pointer reconciliation failed"),
                                }
                            }
                        }
                    }
                }
            }
        })
    }

    pub(crate) async fn set_following(&self, follow: bool) -> Result<(), SandboxStoreError> {
        super::operator::set_following(&self.release.lanes, follow).await
    }

    pub(crate) async fn reconcile_once(&self, lane: ReleasedLane) -> Result<(), SandboxStoreError> {
        let Some(pointer) = &self.pointer else {
            return Ok(());
        };
        let Some(current) = self.release.lanes.load(lane).await? else {
            return Ok(());
        };
        if current.frozen {
            return Ok(());
        }
        let Some(lease) = self.release.lanes.elect(&self.writer, lane).await? else {
            return Ok(());
        };
        let Some(observation) = pointer.observe(lane).await.map_err(unavailable)? else {
            return Ok(());
        };
        let (image, refusal) = match observation {
            PointerObservation::Verified(image) => (image, None),
            PointerObservation::Refused { image, reason } => (image, Some(reason)),
        };
        if current.candidate.as_ref().is_some_and(|candidate| {
            candidate.image == image && matches!(candidate.state, CandidateState::Refused { .. })
        }) {
            // A refused candidate stays refused until the pointer moves.
            return Ok(());
        }
        if image == current.active.image && current.candidate.is_none() {
            return Ok(());
        }
        if image == current.active.image
            || current
                .candidate
                .as_ref()
                .is_none_or(|candidate| candidate.image != image)
            || refusal.is_some()
        {
            return self
                .record_observation(&current, &lease, image, refusal)
                .await;
        }
        let observed = current
            .candidate
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        // Promote only an image the registry still verifies on a second read.
        if pointer.observe(lane).await.map_err(unavailable)?
            != Some(PointerObservation::Verified(image))
        {
            return Ok(());
        }

        let transition = self
            .promote_with_retry(lane, &current, observed, &lease)
            .await?;
        tracing::info!(?lane, previous = %transition.from_image, active = %transition.to_image, "released runtime promoted");
        self.release.refresh().await?;
        Ok(())
    }

    async fn initial_fence_members(&self) -> Result<Vec<String>, SandboxStoreError> {
        let mut members = self.release.lanes.live_member_ids().await?;
        if let Some(local) = self
            .ownership
            .as_deref()
            .and_then(MongoAgentOwnership::admitted_member)
            .filter(|local| !members.iter().any(|id| id == local))
        {
            members.push(local.to_owned());
        }
        Ok(members)
    }

    async fn promote_with_retry(
        &self,
        lane: ReleasedLane,
        current: &ReleasedLaneRecord,
        observed: &layer2_core::released_runtime::CandidateRelease,
        lease: &ResolverLease,
    ) -> Result<layer2_core::released_runtime::ReleasedTransition, SandboxStoreError> {
        let deadline = store_deadline();
        let mut target_members = self.initial_fence_members().await?;
        let mut last = None;
        let mut attempt = 0usize;
        let mut member_refreshes = 0usize;
        while attempt < TRANSACTION_ATTEMPTS {
            if tokio::time::timeout_at(deadline, contention_backoff(attempt))
                .await
                .is_err()
                || tokio::time::Instant::now() >= deadline
            {
                return Err(last.unwrap_or(SandboxStoreError::Conflict));
            }
            let admitted_set: std::collections::BTreeSet<String> =
                target_members.iter().cloned().collect();
            let admitted_ref = self
                .ownership
                .as_deref()
                .and_then(MongoAgentOwnership::admitted_member)
                .map(|_| &admitted_set);
            let (mut session, admission) = self
                .release
                .lanes
                .admitted_session_for_members(self.ownership.as_deref(), &target_members, deadline)
                .await?;
            let result = with_member_permit(admission, async {
                start_transaction(&mut session).await.map_err(unavailable)?;
                let outcome = async {
                    match self
                        .release
                        .lanes
                        .fence_writers(lease, admitted_ref, &mut session)
                        .await?
                    {
                        FenceOutcome::Fenced(_) => {}
                        FenceOutcome::NeedMembers(members) => {
                            return Ok(FenceOutcome::NeedMembers(members));
                        }
                    }
                    if lane == ReleasedLane::Agent
                        && self
                            .release
                            .lanes
                            .unresolved_legacy_dispatches(&mut session)
                            .await?
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let now = layer2_core::now_rfc3339();
                    let ready_lane = current
                        .settle(&observed.observation_id, CandidateState::Ready)
                        .map_err(|_| SandboxStoreError::Conflict)?;
                    let (next, transition) = ready_lane
                        .promote(
                            &PromotionEvidence {
                                image: observed.image.clone(),
                                observation_id: observed.observation_id.clone(),
                                lane_revision: ready_lane.revision,
                            },
                            &now,
                        )
                        .map_err(|_| SandboxStoreError::Conflict)?;
                    self.release
                        .lanes
                        .record_promotion(current, next, transition.clone(), &mut session)
                        .await?;
                    self.release
                        .lanes
                        .finish_promotion(&mut session, &transition)
                        .await?;
                    Ok(FenceOutcome::Fenced(transition))
                }
                .await;
                if matches!(outcome, Err(_) | Ok(FenceOutcome::NeedMembers(_))) {
                    let _ = session.abort_guarded().await;
                }
                outcome
            })
            .await;
            match result {
                Ok(FenceOutcome::Fenced(value)) => return Ok(value),
                Ok(FenceOutcome::NeedMembers(members)) => {
                    member_refreshes += 1;
                    if member_refreshes > TRANSACTION_ATTEMPTS {
                        return Err(SandboxStoreError::Conflict);
                    }
                    target_members = members;
                }
                Err(error) if matches!(&error, SandboxStoreError::Unavailable(text) if text == WRITE_CONFLICT) =>
                {
                    last = Some(error);
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or(SandboxStoreError::Conflict))
    }

    async fn record_observation(
        &self,
        current: &ReleasedLaneRecord,
        lease: &ResolverLease,
        image: String,
        refusal: Option<&'static str>,
    ) -> Result<(), SandboxStoreError> {
        let lane = current.lane;
        let lane_name = if lane == ReleasedLane::Machine {
            "machine"
        } else {
            "agent"
        };
        // The same-session lane revision CAS chooses a single observation.
        // Retries from that predecessor therefore use the same identity.
        let revision = current
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let observation_id = format!("released:{lane_name}:{revision}");
        let mut next = current
            .observe(image, observation_id, &layer2_core::now_rfc3339())
            .map_err(|_| SandboxStoreError::Conflict)?;
        if let (Some(candidate), Some(reason)) = (&next.candidate, refusal) {
            next = next
                .settle(
                    &candidate.observation_id,
                    CandidateState::Refused {
                        reason: reason.into(),
                    },
                )
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        let candidate = next
            .candidate
            .as_ref()
            .map(|candidate| candidate.image.clone());
        let has_candidate = next.candidate.is_some();
        let deadline = store_deadline();
        let mut target_members = self.initial_fence_members().await?;
        let mut last = None;
        let mut attempt = 0usize;
        let mut member_refreshes = 0usize;
        while attempt < TRANSACTION_ATTEMPTS {
            if tokio::time::timeout_at(deadline, contention_backoff(attempt))
                .await
                .is_err()
                || tokio::time::Instant::now() >= deadline
            {
                return Err(last.unwrap_or(SandboxStoreError::Conflict));
            }
            let admitted_set: std::collections::BTreeSet<String> =
                target_members.iter().cloned().collect();
            let admitted_ref = self
                .ownership
                .as_deref()
                .and_then(MongoAgentOwnership::admitted_member)
                .map(|_| &admitted_set);
            let (mut session, admission) = self
                .release
                .lanes
                .admitted_session_for_members(self.ownership.as_deref(), &target_members, deadline)
                .await?;
            let result = with_member_permit(admission, async {
                start_transaction(&mut session).await.map_err(unavailable)?;
                let outcome = async {
                    match self
                        .release
                        .lanes
                        .fence_writers(lease, admitted_ref, &mut session)
                        .await?
                    {
                        FenceOutcome::Fenced(_) => {}
                        FenceOutcome::NeedMembers(members) => {
                            return Ok(FenceOutcome::NeedMembers(members));
                        }
                    }
                    if lane == ReleasedLane::Agent
                        && has_candidate
                        && refusal.is_none()
                        && self
                            .release
                            .lanes
                            .unresolved_legacy_dispatches(&mut session)
                            .await?
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    self.release
                        .lanes
                        .replace(current, next.clone(), Some(&mut session))
                        .await?;
                    session.commit_guarded().await.map_err(unavailable)?;
                    Ok(FenceOutcome::Fenced(()))
                }
                .await;
                if matches!(outcome, Err(_) | Ok(FenceOutcome::NeedMembers(_))) {
                    let _ = session.abort_guarded().await;
                }
                outcome
            })
            .await;
            match result {
                Ok(FenceOutcome::Fenced(())) => {
                    tracing::info!(
                        ?lane,
                        ?candidate,
                        ?refusal,
                        "released runtime pointer observed"
                    );
                    return Ok(());
                }
                Ok(FenceOutcome::NeedMembers(members)) => {
                    member_refreshes += 1;
                    if member_refreshes > TRANSACTION_ATTEMPTS {
                        return Err(SandboxStoreError::Conflict);
                    }
                    target_members = members;
                }
                Err(error) if matches!(&error, SandboxStoreError::Unavailable(text) if text == WRITE_CONFLICT) =>
                {
                    last = Some(error);
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or(SandboxStoreError::Conflict))
    }
}

fn unavailable(_: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable("runtime pointer decision could not be completed".into())
}
