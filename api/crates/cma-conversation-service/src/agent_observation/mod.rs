//! Shared verified observations. Subscriber permissions are never cached.
mod commands;
mod output;
mod source_page;
mod worker;
use crate::observation_cache_admission_rules::{observation_readiness, ObservationReadiness};
use crate::observation_refresh_rules::{
    observation_retained_lane, ObservationLaneAdmission, ObservationToken,
};
use crate::observation_release_rules::{observation_fence_step, ObservationFenceStep};
use crate::observation_renewal_rules::{observation_renewal, ObservationRenewal};
use cma_conversation_domain::observation_cache::Cache;
pub use cma_conversation_domain::observation_cache::{MAX_CACHED_BYTES, MAX_PAGE_BYTES};
mod read_port;

use layer2_core::sandbox::{
    AgentEventStreamAuthorization, AgentEventStreamHeader, AgentReadError, AgentReadService,
};
use layer2_core::{resource_access::ResourceAccessSnapshot, AgentId};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};

use crate::observation_subscription_rules::{
    observation_abort_hint, observation_lane_hint, observation_lane_retirement, observation_notice,
    observation_routed_agent, observation_subscriber_count, observation_subscription_current,
    observation_subscription_custody, observation_subscription_scope, observation_subscription_slot,
    ObservationAbortHint, ObservationLaneRetirement, ObservationNotice, ObservationSubscriberChange,
    SubscriptionCurrent, SubscriptionCustody, SubscriptionScope, SubscriptionSlot,
};
pub use crate::observation_subscription_rules::{MAX_OBSERVED_AGENTS, MAX_OBSERVERS};
pub const MAX_OBSERVATION_COHORT: usize = 100;
pub const OBSERVATION_INTERVAL: Duration = Duration::from_secs(1);

use layer2_core::sandbox::agent_observation::unavailable;
pub use layer2_core::sandbox::agent_observation::{
    AgentObservationRefresh, AgentObservationStore, AgentObservationSubscription,
    AgentObservationToken, ObservationMemo, ObservationMemoEncode, ObservationMemoUpdate,
    ObservationOutput, ObservationPageLoad, ObservationReads, ObservationSourcePage,
    ObservationSubscription, ObservedCommand,
};

// formal: no decision — Borrow the four original observation token fields.
fn observation_token(token: &AgentObservationToken) -> ObservationToken<'_> {
    (
        token.agent_id.as_str(),
        token.created_at.as_str(),
        token.instance_id.as_str(),
        token.epoch,
    )
}

// formal: core — Read the second readiness source only after the first succeeds. | observation_cache_admission_rules::observation_readiness
fn observation_reads_ready(first: bool, second: impl FnOnce() -> bool) -> bool {
    let checked = observation_readiness(first, None);
    let second = (checked == ObservationReadiness::InspectSecond).then(second);
    observation_readiness(first, second) == ObservationReadiness::Available
}

/// Read custody is separate from permission and from native effect ownership.
pub struct AgentObservationAuthority {
    pub token: AgentObservationToken,
    deadline: watch::Sender<Option<Instant>>,
}
impl AgentObservationAuthority {
    // formal: no decision — Construct the original authority with its supplied deadline and token.
    pub fn new(token: AgentObservationToken, until: Instant) -> Arc<Self> {
        Arc::new(Self {
            token,
            deadline: watch::channel(Some(until)).0,
        })
    }
    // formal: core — Sample the retained deadline once while the observation guard is held. | observation_renewal_rules::observation_renewal
    pub fn current(&self) -> bool {
        let deadline = self
            .deadline
            .borrow()
            .map(|until| Instant::now().cmp(&until));
        observation_renewal(deadline, None) == ObservationRenewal::ObserveProposed
    }
    // formal: no decision — Clear the retained deadline and notify the original watch receivers.
    pub fn revoke(&self) {
        self.deadline.send_replace(None);
    }
    // formal: core — Use the original two deadline samples and apply the checked renewal result under the watch guard. | observation_renewal_rules::observation_renewal
    pub fn renew(&self, until: Instant) -> Result<(), AgentReadError> {
        let mut valid = false;
        self.deadline.send_modify(|deadline| {
            use crate::observation_renewal_rules::{observation_renewal, ObservationRenewal};

            let retained = deadline.map(|old| Instant::now().cmp(&old));
            let proposed = (observation_renewal(retained, None)
                == ObservationRenewal::ObserveProposed)
                .then(|| Instant::now().cmp(&until));
            valid = observation_renewal(retained, proposed) == ObservationRenewal::Renew;
            *deadline = valid.then_some(until);
        });
        if valid {
            Ok(())
        } else {
            Err(unavailable())
        }
    }
}

tokio::task_local! {
    static READ_CUSTODY: Arc<AgentObservationAuthority>;
    static DURABLE_READ_FALLBACK: ();
}

/// Available only while opening a routed read. It grants no native effects.
// formal: core — Return the exact Agent of the live task-local observation scope. | observation_subscription_rules::observation_routed_agent
pub fn observation_agent() -> Option<AgentId> {
    READ_CUSTODY
        .try_with(|authority| {
            observation_routed_agent(authority.current(), &authority.token.agent_id).cloned()
        })
        .ok()
        .flatten()
}

/// A control may observe durable results without another
/// shared subscription when observer admission is full. This changes no access
/// checks or release fences and grants no read custody or native authority.
// formal: no decision — Run the given future in the original durable-read scope.
pub async fn durable_read_scope<F: std::future::Future>(future: F) -> F::Output {
    DURABLE_READ_FALLBACK.scope((), future).await
}

/// A stream can outlive the request scope that selected durable reads.
// formal: no decision — Return whether the current task has the durable-read scope.
pub fn durable_read_fallback() -> bool {
    DURABLE_READ_FALLBACK.try_with(|_| ()).is_ok()
}

// formal: no decision — Run the given future with the supplied observation authority.
pub async fn observation_scope<F: std::future::Future>(
    authority: Arc<AgentObservationAuthority>,
    future: F,
) -> F::Output {
    READ_CUSTODY.scope(authority, future).await
}

struct Lane {
    authority: Arc<AgentObservationAuthority>,
    flight: Arc<tokio::sync::Mutex<()>>,
    output_waiters: Arc<Mutex<output::GenerationWaiters>>,
    hint_task: Option<tokio::task::JoinHandle<()>>,
    subscribers: BTreeMap<u64, Subscriber>,
}
impl Drop for Lane {
    // formal: core — Abort the one retained hint watcher only if this lane owns it. | observation_subscription_rules::observation_abort_hint
    fn drop(&mut self) {
        if let ObservationAbortHint::Abort(task) = observation_abort_hint(self.hint_task.as_ref()) {
            task.abort();
        }
    }
}
struct Subscriber {
    authorization: AgentEventStreamAuthorization,
    terminal: bool,
    notice: watch::Sender<Option<Result<AgentEventStreamHeader, AgentReadError>>>,
}
struct Registry {
    lanes: BTreeMap<String, Lane>,
    next_id: u64,
    subscribers: usize,
}
struct Fence {
    authorization: AgentEventStreamAuthorization,
    reply: oneshot::Sender<Result<ResourceAccessSnapshot, AgentReadError>>,
}

pub struct AgentObservationService {
    reads: Arc<AgentReadService>,
    store: Arc<dyn AgentObservationStore>,
    registry: Mutex<Registry>,
    fences: mpsc::Sender<Fence>,
    commands: mpsc::Sender<commands::Request>,
    cache: Mutex<Cache>,
    updates: std::sync::OnceLock<Arc<dyn layer2_core::sandbox::AgentUpdateRecorder>>,
    hinted: Mutex<std::collections::BTreeSet<String>>,
    wake: tokio::sync::Notify,
}

impl AgentObservationService {
    // formal: no decision — Construct the original registry and channels and install their two workers.
    pub fn new(reads: Arc<AgentReadService>, store: Arc<dyn AgentObservationStore>) -> Arc<Self> {
        let (fences, receive) = mpsc::channel(MAX_OBSERVERS);
        let (commands, command_receive) = mpsc::channel(MAX_OBSERVERS);
        let service = Arc::new(Self {
            reads,
            store,
            fences,
            commands,
            cache: Mutex::default(),
            updates: std::sync::OnceLock::new(),
            hinted: Mutex::default(),
            wake: tokio::sync::Notify::new(),
            registry: Mutex::new(Registry {
                lanes: BTreeMap::new(),
                next_id: 0,
                subscribers: 0,
            }),
        });
        tokio::spawn(worker::run(Arc::downgrade(&service), receive));
        tokio::spawn(commands::run(Arc::downgrade(&service), command_receive));
        service
    }

    // formal: no decision — Install the original hint recorder once and forward the existing installation failure.
    pub fn install_hints(
        &self,
        updates: Arc<dyn layer2_core::sandbox::AgentUpdateRecorder>,
    ) -> Result<(), AgentReadError> {
        self.updates.set(updates).map_err(|_| unavailable())
    }

    // formal: core — A hint reaches the exact Agent still in the registry before the original wake. | observation_subscription_rules::observation_lane_hint
    fn hint_task(self: &Arc<Self>, id: &AgentId) -> Option<tokio::task::JoinHandle<()>> {
        let mut heads = self.updates.get()?.subscribe_head(id)?;
        let service = Arc::downgrade(self);
        let id = id.to_string();
        Some(tokio::spawn(async move {
            while heads.recv().await.is_ok() {
                let Some(service) = service.upgrade() else {
                    return;
                };
                let registry = service.registry.lock().unwrap();
                if let Some(agent) = observation_lane_hint(registry.lanes.contains_key(&id), &id) {
                    service.hinted.lock().unwrap().insert(agent.clone());
                    service.wake.notify_one();
                }
            }
        }))
    }

    // formal: core — Check scope, stale-lane replacement, capacity, retained authority and subscriber accounting under the original guards. | observation_subscription_rules::observation_subscription_scope, observation_subscription_rules::observation_lane_retirement, observation_subscription_rules::observation_subscription_slot, observation_refresh_rules::observation_retained_lane, observation_subscription_rules::observation_subscriber_count
    pub fn subscribe(
        self: &Arc<Self>,
        authorization: AgentEventStreamAuthorization,
    ) -> Result<AgentObservationSubscription, AgentReadError> {
        let authority = READ_CUSTODY
            .try_with(Arc::clone)
            .map_err(|_| unavailable())?;
        let live = self.store.ready().then(|| authority.current());
        let held_agent = authority.token.agent_id.as_str();
        let requested_agent = authorization.observation_agent_id().as_str();
        let held_created = authority.token.created_at.as_str();
        if observation_subscription_scope(live, held_agent, held_created, requested_agent, None)
            != SubscriptionScope::InspectIncarnation
            || observation_subscription_scope(
                live,
                held_agent,
                held_created,
                requested_agent,
                Some(authorization.incarnation()),
            ) != SubscriptionScope::Allowed
        {
            return Err(unavailable());
        }
        let mut registry = self.registry.lock().unwrap();
        let agent = authorization.observation_agent_id().to_string();
        let current = registry.lanes.get(&agent).map(|lane| lane.authority.current());
        if observation_lane_retirement(ObservationLaneRetirement::Replace(current)) {
            if let Some(lane) = registry.lanes.remove(&agent) {
                lane.authority.revoke();
                let removed = lane.subscribers.len();
                let total = registry.subscribers;
                registry.subscribers = observation_subscriber_count(
                    total,
                    ObservationSubscriberChange::Removed(removed),
                )
                .unwrap_or_else(|| total - removed);
            }
        }
        let subscribers = registry.subscribers;
        let last_id = registry.next_id;
        if observation_subscription_slot(subscribers, None, last_id)
            != SubscriptionSlot::InspectLane
        {
            return Err(unavailable());
        }
        let existing = registry.lanes.contains_key(&agent);
        let lane = (existing, if existing { 0 } else { registry.lanes.len() });
        let SubscriptionSlot::Allocated(id) =
            observation_subscription_slot(subscribers, Some(lane), last_id)
        else {
            return Err(unavailable());
        };
        registry.next_id = id;
        let lane = registry.lanes.entry(agent).or_insert_with(|| Lane {
            authority: authority.clone(),
            flight: Arc::new(tokio::sync::Mutex::new(())),
            output_waiters: Arc::default(),
            hint_task: self.hint_task(authorization.observation_agent_id()),
            subscribers: BTreeMap::new(),
        });
        let retained = observation_token(&lane.authority.token);
        let requested = observation_token(&authority.token);
        if observation_retained_lane(requested, retained, None)
            != ObservationLaneAdmission::InspectCurrent
        {
            return Err(unavailable());
        }
        if observation_retained_lane(requested, retained, Some(lane.authority.current()))
            != ObservationLaneAdmission::Current
        {
            return Err(unavailable());
        }
        let authority = lane.authority.clone();
        let (notice, receiver) = watch::channel(None);
        lane.subscribers.insert(
            id,
            Subscriber {
                authorization: authorization.clone(),
                terminal: false,
                notice,
            },
        );
        let total = registry.subscribers;
        registry.subscribers = observation_subscriber_count(total, ObservationSubscriberChange::Added)
            .unwrap_or_else(|| total + 1);
        Ok(AgentObservationSubscription::new(
            LocalObservationSubscription {
                service: Arc::downgrade(self),
                authority,
                authorization,
                id,
                receiver,
            },
        ))
    }

    // formal: core — Admit the release send and one bounded reply in the original order. | observation_release_rules::observation_fence_step
    pub async fn fresh(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<ResourceAccessSnapshot, AgentReadError> {
        let ready = self.store.ready();
        if observation_fence_step(ready, None) != ObservationFenceStep::Submit {
            return Err(unavailable());
        }
        let (reply, receive) = oneshot::channel();
        let submitted = self
            .fences
            .try_send(Fence {
                authorization: authorization.clone(),
                reply,
            })
            .is_ok();
        if observation_fence_step(ready, Some(submitted)) != ObservationFenceStep::Receive {
            return Err(unavailable());
        }
        authorization
            .bounded(async { receive.await.map_err(|_| unavailable())? })
            .await
    }
}

/// One coalesced notification slot. Durable payload is fetched through a cursor;
/// a slow reader never builds an unbounded event backlog in the observer.
struct LocalObservationSubscription {
    service: Weak<AgentObservationService>,
    authority: Arc<AgentObservationAuthority>,
    authorization: AgentEventStreamAuthorization,
    id: u64,
    receiver: watch::Receiver<Option<Result<AgentEventStreamHeader, AgentReadError>>>,
}
#[async_trait::async_trait]
impl ObservationSubscription for LocalObservationSubscription {
    // formal: no decision — Return the subscriber's existing allocated ID.
    fn id(&self) -> u64 {
        self.id
    }
    // formal: core — After the original watch wake, read only a current subscription and return the exact notice. | observation_subscription_rules::observation_notice
    async fn changed(&mut self) -> Result<AgentEventStreamHeader, AgentReadError> {
        use layer2_core::sandbox::agent_event_read_diagnostics as diagnostics;
        diagnostics::phase("shared_observation_update");
        self.authorization
            .clone()
            .bounded(async {
                self.receiver.changed().await.map_err(|_| unavailable())?;
                let current = self.current();
                if !matches!(
                    observation_notice::<AgentEventStreamHeader, AgentReadError>(current, None),
                    ObservationNotice::Inspect
                ) {
                    return Err(unavailable());
                }
                let notice = self.receiver.borrow_and_update().clone();
                match observation_notice(current, Some(notice)) {
                    ObservationNotice::Deliver(result) => result,
                    _ => Err(unavailable()),
                }
            })
            .await
            .inspect_err(diagnostics::failed)
    }
    // formal: core — Check the original notice, then custody if reached, under the same notice read guard. | observation_subscription_rules::observation_subscription_current
    fn current(&self) -> bool {
        let notice = self.receiver.borrow();
        let notice_error = notice.as_ref().is_some_and(Result::is_err);
        let inspected = observation_subscription_current(notice_error, None);
        let lost = (inspected == SubscriptionCurrent::InspectCustody).then(|| self.custody_lost());
        observation_subscription_current(notice_error, lost) == SubscriptionCurrent::Current
    }

    /// Reports observation infrastructure loss independently of the caller's
    /// policy decision and of subscriber admission limits.
    // formal: core — Observe lease, Store and unavailable notice in the checked order. | observation_subscription_rules::observation_subscription_custody
    fn custody_lost(&self) -> bool {
        let live = self.authority.current();
        let checked = observation_subscription_custody(live, None, None);
        let ready = (checked == SubscriptionCustody::InspectStore).then(|| {
            self.service
                .upgrade()
                .is_some_and(|service| service.store.ready())
        });
        let checked = observation_subscription_custody(live, ready, None);
        let unavailable = (checked == SubscriptionCustody::InspectNotice).then(|| {
            matches!(
                self.receiver.borrow().as_ref(),
                Some(Err(AgentReadError::Unavailable(_)))
            )
        });
        observation_subscription_custody(live, ready, unavailable) == SubscriptionCustody::Lost
    }
}
impl Drop for LocalObservationSubscription {
    // formal: core — Account only for a removed subscriber and retire the lane and hint only after the last one leaves. | observation_subscription_rules::observation_subscriber_count, observation_subscription_rules::observation_lane_retirement
    fn drop(&mut self) {
        let Some(service) = self.service.upgrade() else {
            return;
        };
        let mut registry = service.registry.lock().unwrap();
        let agent = self.authorization.observation_agent_id().to_string();
        if let Some(lane) = registry.lanes.get_mut(&agent) {
            if lane.subscribers.remove(&self.id).is_some() {
                let total = registry.subscribers;
                registry.subscribers =
                    observation_subscriber_count(total, ObservationSubscriberChange::Removed(1))
                        .unwrap_or_else(|| total - 1);
            }
        }
        let remaining = registry.lanes.get(&agent).map(|lane| lane.subscribers.len());
        if observation_lane_retirement(ObservationLaneRetirement::Released(remaining)) {
            registry.lanes.remove(&agent);
            service.hinted.lock().unwrap().remove(&agent);
        }
    }
}
