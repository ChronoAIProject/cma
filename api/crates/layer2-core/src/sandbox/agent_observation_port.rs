//! Retained observation data and Store effects shared with Conversation Service.

use super::{
    store::{AgentResponseLogWindow, SandboxStoreError},
    Agent, AgentEventStreamAuthorization, AgentEventStreamHeader, AgentLogEntry, AgentReadError,
};
use crate::{resource_access::ResourceAccessSnapshot, AgentId};
use std::{any::Any, future::Future, pin::Pin, sync::Arc};
use tokio::{sync::OwnedMutexGuard, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentObservationToken {
    pub agent_id: AgentId,
    pub created_at: String,
    pub instance_id: String,
    pub epoch: u64,
}

pub struct AgentObservationRefresh {
    pub token: AgentObservationToken,
    pub until: Instant,
    /// None means another claimed refresh has not yet reached its next slot.
    pub snapshot: Option<Result<ResourceAccessSnapshot, AgentReadError>>,
}

#[derive(Clone)]
pub struct ObservedCommand {
    pub record: super::agent_io::AdmittedAgentCommand,
    pub review_required: bool,
}

#[async_trait::async_trait]
pub trait AgentObservationStore: Send + Sync {
    fn ready(&self) -> bool;
    async fn source_generation(
        &self,
        agent: &super::Agent,
    ) -> Result<Option<Vec<u8>>, super::store::SandboxStoreError>;
    /// Bind reusable output evidence to its independently published projection
    /// generation and current integrity state as well as the aggregate.
    async fn output_generation(
        &self,
        agent: &super::Agent,
    ) -> Result<Option<Vec<u8>>, super::store::SandboxStoreError> {
        self.source_generation(agent).await
    }
    async fn commands(
        &self,
        _ids: &[crate::ids::AgentResponseId],
    ) -> Result<Vec<Result<ObservedCommand, AgentReadError>>, AgentReadError> {
        Err(unavailable())
    }
    /// Current read custody and resource facts for release requests only. No
    /// earlier observation is permission to release a later buffered result.
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError>;
    /// Atomically claim periodic slots, renew exact read epochs, then read fresh
    /// facts for the claimed cohort. Successors retain the next-refresh bound.
    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError>;
}

// formal: no decision — Return the original unavailable shared-observation error.
pub(super) fn unavailable() -> AgentReadError {
    AgentReadError::Unavailable(
        "shared observation unavailable; reconnect from acknowledged progress".into(),
    )
}

/// Shared immutable payloads. Each reader retains its own release authority.
pub type ObservationMemo = Arc<dyn Any + Send + Sync>;
pub type ObservationPageLoad<'a> = Pin<
    Box<dyn Future<Output = Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>> + Send + 'a>,
>;
pub type ObservationMemoUpdate<'a> =
    Box<dyn FnOnce(Option<ObservationMemo>, usize) -> Option<(ObservationMemo, usize)> + 'a>;
pub type ObservationMemoEncode<'a> =
    Box<dyn FnOnce(usize) -> Option<(ObservationMemo, usize)> + 'a>;

pub struct ObservationSourcePage {
    pub entries: Option<Arc<Vec<AgentLogEntry>>>,
    // The caller must hold the original load guard until its entries have been consumed.
    _flight: Option<OwnedMutexGuard<()>>,
}

impl ObservationSourcePage {
    // formal: no decision — Carry the original source page and its load guard.
    pub fn new(
        entries: Option<Arc<Vec<AgentLogEntry>>>,
        flight: Option<OwnedMutexGuard<()>>,
    ) -> Self {
        Self {
            entries,
            _flight: flight,
        }
    }
}

#[async_trait::async_trait]
pub trait ObservationSubscription: Send + Sync {
    fn id(&self) -> u64;
    fn current(&self) -> bool;
    fn custody_lost(&self) -> bool;
    async fn changed(&mut self) -> Result<AgentEventStreamHeader, AgentReadError>;
}

/// The observer's lifetime and original drop effects belong to this handle.
pub struct AgentObservationSubscription(Box<dyn ObservationSubscription>);

impl AgentObservationSubscription {
    // formal: no decision — Carry the original subscription and its drop effects.
    pub fn new(subscription: impl ObservationSubscription + 'static) -> Self {
        Self(Box::new(subscription))
    }

    // formal: no decision — Forward the assigned subscriber identity.
    pub(super) fn id(&self) -> u64 {
        self.0.id()
    }

    // formal: no decision — Forward the original observation result.
    pub async fn changed(&mut self) -> Result<AgentEventStreamHeader, AgentReadError> {
        self.0.changed().await
    }

    // formal: no decision — Forward the observer's current-state decision.
    pub fn current(&self) -> bool {
        self.0.current()
    }

    // formal: no decision — Forward the observer's custody decision.
    pub fn custody_lost(&self) -> bool {
        self.0.custody_lost()
    }
}

pub trait ObservationOutput: Send + Sync {
    fn identity(&self) -> Vec<u8>;
    fn previous_window(&self) -> Option<Arc<AgentResponseLogWindow>>;
    fn remember_window(&self, window: AgentResponseLogWindow);
    fn lookup(&self, coordinate: &[u8]) -> Option<ObservationMemo>;

    /// Execute the encoder only if the original output flight may still write.
    fn insert_encoded(&self, coordinate: &[u8], encode: ObservationMemoEncode<'_>);
}

impl dyn ObservationOutput + '_ {
    pub(super) fn get<T: Send + Sync + 'static>(&self, coordinate: &[u8]) -> Option<Arc<T>> {
        self.lookup(coordinate)?.downcast().ok()
    }

    pub(super) fn insert<T: serde::Serialize + Send + Sync + 'static>(
        &self,
        coordinate: &[u8],
        value: T,
    ) {
        self.insert_encoded(
            coordinate,
            Box::new(|limit| {
                let bytes = serde_json::to_vec(&value).ok()?.len();
                if bytes > limit {
                    return None;
                }
                Some((Arc::new(value), bytes))
            }),
        );
    }
}

#[async_trait::async_trait]
pub trait ObservationReads: Send + Sync {
    fn routed_agent(&self) -> Option<AgentId>;
    fn durable_read_fallback(&self) -> bool;

    fn subscribe(
        self: Arc<Self>,
        authorization: AgentEventStreamAuthorization,
    ) -> Result<AgentObservationSubscription, AgentReadError>;

    async fn fresh(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<ResourceAccessSnapshot, AgentReadError>;

    async fn command(
        &self,
        authorization: &AgentEventStreamAuthorization,
        response: &crate::ids::AgentResponseId,
    ) -> Result<Arc<ObservedCommand>, AgentReadError>;

    async fn source_page<'a>(
        &'a self,
        agent: &'a Agent,
        coordinates: (u64, u64, u16, bool),
        load: Box<dyn FnOnce() -> ObservationPageLoad<'a> + Send + 'a>,
    ) -> Result<ObservationSourcePage, SandboxStoreError>;

    async fn output_flight<'a>(
        &'a self,
        agent: &Agent,
        turn: Option<u64>,
        opening: bool,
    ) -> Result<Option<Box<dyn ObservationOutput + 'a>>, SandboxStoreError>;

    /// Call the typed reader's update once, under the same cache lock.
    fn memoize_fold(
        &self,
        type_name: &'static str,
        fingerprint: [u8; 32],
        update: ObservationMemoUpdate<'_>,
    );
}
