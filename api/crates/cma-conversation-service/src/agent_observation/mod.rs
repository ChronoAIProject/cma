//! Shared verified observations. Subscriber permissions are never cached.
mod commands;
mod output;
mod source_page;
mod worker;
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
    observation_subscription_scope, observation_subscription_slot, SubscriptionScope,
    SubscriptionSlot,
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

/// Read custody is separate from permission and from native effect ownership.
pub struct AgentObservationAuthority {
    pub token: AgentObservationToken,
    deadline: watch::Sender<Option<Instant>>,
}
impl AgentObservationAuthority {
    pub fn new(token: AgentObservationToken, until: Instant) -> Arc<Self> {
        Arc::new(Self {
            token,
            deadline: watch::channel(Some(until)).0,
        })
    }
    pub fn current(&self) -> bool {
        self.deadline
            .borrow()
            .is_some_and(|until| Instant::now() < until)
    }
    pub fn revoke(&self) {
        self.deadline.send_replace(None);
    }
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
pub fn observation_agent() -> Option<AgentId> {
    READ_CUSTODY
        .try_with(|authority| {
            authority
                .current()
                .then(|| authority.token.agent_id.clone())
        })
        .ok()
        .flatten()
}

/// A control may observe durable results without another
/// shared subscription when observer admission is full. This changes no access
/// checks or release fences and grants no read custody or native authority.
pub async fn durable_read_scope<F: std::future::Future>(future: F) -> F::Output {
    DURABLE_READ_FALLBACK.scope((), future).await
}

/// A stream can outlive the request scope that selected durable reads.
pub fn durable_read_fallback() -> bool {
    DURABLE_READ_FALLBACK.try_with(|_| ()).is_ok()
}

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
    fn drop(&mut self) {
        if let Some(task) = &self.hint_task {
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

    pub fn install_hints(
        &self,
        updates: Arc<dyn layer2_core::sandbox::AgentUpdateRecorder>,
    ) -> Result<(), AgentReadError> {
        self.updates.set(updates).map_err(|_| unavailable())
    }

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
                if registry.lanes.contains_key(&id) {
                    service.hinted.lock().unwrap().insert(id.clone());
                    service.wake.notify_one();
                }
            }
        }))
    }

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
        if registry
            .lanes
            .get(&agent)
            .is_some_and(|lane| !lane.authority.current())
        {
            if let Some(lane) = registry.lanes.remove(&agent) {
                lane.authority.revoke();
                registry.subscribers -= lane.subscribers.len();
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
        if lane.authority.token != authority.token || !lane.authority.current() {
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
        registry.subscribers += 1;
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

    pub async fn fresh(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<ResourceAccessSnapshot, AgentReadError> {
        if !self.store.ready() {
            return Err(unavailable());
        }
        let (reply, receive) = oneshot::channel();
        self.fences
            .try_send(Fence {
                authorization: authorization.clone(),
                reply,
            })
            .map_err(|_| unavailable())?;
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
    fn id(&self) -> u64 {
        self.id
    }
    async fn changed(&mut self) -> Result<AgentEventStreamHeader, AgentReadError> {
        use layer2_core::sandbox::agent_event_read_diagnostics as diagnostics;
        diagnostics::phase("shared_observation_update");
        self.authorization
            .clone()
            .bounded(async {
                self.receiver.changed().await.map_err(|_| unavailable())?;
                if !self.current() {
                    return Err(unavailable());
                }
                self.receiver
                    .borrow_and_update()
                    .clone()
                    .ok_or_else(unavailable)?
            })
            .await
            .inspect_err(diagnostics::failed)
    }
    fn current(&self) -> bool {
        !self.receiver.borrow().as_ref().is_some_and(Result::is_err) && !self.custody_lost()
    }

    /// Reports observation infrastructure loss independently of the caller's
    /// policy decision and of subscriber admission limits.
    fn custody_lost(&self) -> bool {
        !self.authority.current()
            || self
                .service
                .upgrade()
                .is_none_or(|service| !service.store.ready())
            || matches!(
                self.receiver.borrow().as_ref(),
                Some(Err(AgentReadError::Unavailable(_)))
            )
    }
}
impl Drop for LocalObservationSubscription {
    fn drop(&mut self) {
        let Some(service) = self.service.upgrade() else {
            return;
        };
        let mut registry = service.registry.lock().unwrap();
        let agent = self.authorization.observation_agent_id().to_string();
        if let Some(lane) = registry.lanes.get_mut(&agent) {
            if lane.subscribers.remove(&self.id).is_some() {
                registry.subscribers -= 1;
            }
        }
        if registry
            .lanes
            .get(&agent)
            .is_some_and(|lane| lane.subscribers.is_empty())
        {
            registry.lanes.remove(&agent);
            service.hinted.lock().unwrap().remove(&agent);
        }
    }
}
