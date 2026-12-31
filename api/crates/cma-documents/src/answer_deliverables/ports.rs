use crate::{
    agent_artifacts::ArtifactAccess, deliverable_reference::InvalidDeliverableReference,
    deliverable_status::ObservedDeliverableFailure, document_artifacts::DocumentError,
};
use cma_types::{AgentId, Caller};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::{DeliverableRuntimeLineage, DeliverableTaskAgent, DeliverableTaskStore};

pub struct DeliverableAccess<'a, C> {
    pub caller: &'a Caller,
    pub context: Option<&'a C>,
    pub credential: Option<&'a str>,
    pub document_token: Option<&'a str>,
}

#[derive(Debug)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliverableError<A, R, F> {
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Answer(A),
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Artifact(R),
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Document(DocumentError),
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    File(F),
    #[cfg_attr(not(verus_keep_ghost), error("This resource capability is unavailable"))]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error("Invalid deliverable reference"))]
    Invalid,
    #[cfg_attr(not(verus_keep_ghost), error("Deliverable is not part of this final answer"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("Deliverable bytes differ from the referenced version"))]
    Changed,
}

impl<A, R, F> From<DocumentError> for DeliverableError<A, R, F> {
    // formal: no decision — Carry the original document error in its service variant.
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl<A, R, F> From<InvalidDeliverableReference> for DeliverableError<A, R, F> {
    // formal: no decision — Convert the reference codec's single refusal to the service error.
    fn from(_: InvalidDeliverableReference) -> Self {
        Self::Invalid
    }
}

pub trait DeliverablePorts: Send + Sync + 'static {
    type Artifacts: ArtifactAccess;
    type Reads: DeliverableAnswerReads<<Self::Artifacts as ArtifactAccess>::Context>;
    type Files: DeliverableFiles<<Self::Artifacts as ArtifactAccess>::Context>;
    type Tasks: DeliverableTaskStore<
            Agent = <Self::Reads as DeliverableAnswerReads<
                <Self::Artifacts as ArtifactAccess>::Context,
            >>::TaskAgent,
        > + ?Sized;

    fn file_failure(
        error: &<Self::Files as DeliverableFiles<
        <Self::Artifacts as ArtifactAccess>::Context,
    >>::Error,
    ) -> ObservedDeliverableFailure;
    fn sandbox_home() -> &'static str;
    fn invalid_file_path(
    ) -> <Self::Files as DeliverableFiles<<Self::Artifacts as ArtifactAccess>::Context>>::Error;
    fn artifact_refused(error: &<Self::Artifacts as ArtifactAccess>::Error) -> bool;
}

#[async_trait::async_trait]
pub trait DeliverableAnswerReads<C: Sync>: Send + Sync {
    type Error: std::error::Error + Send + 'static;
    type Answer: Send + Sync;
    type TaskAgent: DeliverableTaskAgent;
    type Lineage: Send + Sync;

    async fn check_agent(&self, caller: &Caller, agent: &AgentId) -> Result<(), Self::Error>;
    async fn final_answer(
        &self,
        caller: &Caller,
        context: Option<&C>,
        credential: Option<&str>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<Self::Answer, Self::Error>;
    async fn validate_final_answer(&self, answer: &Self::Answer) -> Result<(), Self::Error>;
    fn answer_turn(&self, answer: &Self::Answer) -> u64;
    fn answer_content<'a>(&self, answer: &'a Self::Answer) -> &'a str;
    async fn require_owned_final_answer(
        &self,
        caller: &Caller,
        agent: &AgentId,
        answer: u64,
    ) -> Result<(), Self::Error>;
    async fn lineage(&self, caller: &Caller, agent: &AgentId)
        -> Result<Self::Lineage, Self::Error>;
    fn runtime_lineage<'a>(&self, lineage: &'a Self::Lineage) -> DeliverableRuntimeLineage<'a>;
    async fn task_agent(
        &self,
        caller: &Caller,
        agent: &AgentId,
    ) -> Result<Self::TaskAgent, Self::Error>;
}

#[async_trait::async_trait]
pub trait DeliverableFiles<C: Sync>: Send + Sync {
    type Error: std::error::Error + Send + 'static;
    type Receipt: Send + Sync;

    async fn check_read(
        &self,
        caller: &Caller,
        context: Option<&C>,
        credential: Option<&str>,
        agent: &AgentId,
        path: &str,
    ) -> Result<(), Self::Error>;
    async fn read(
        &self,
        caller: &Caller,
        context: Option<&C>,
        credential: Option<&str>,
        agent: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<Self::Receipt, Self::Error>;
    fn receipt<'a>(&self, receipt: &'a Self::Receipt) -> (&'a str, u64, &'a str);
    fn content(&self, receipt: &Self::Receipt) -> Result<Vec<u8>, Self::Error>;
}
