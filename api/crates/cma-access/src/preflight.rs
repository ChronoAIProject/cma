//! Authorized metadata-only dry-run. No log access, admission or runtime calls.
use std::sync::Arc;

use serde::Serialize;

use cma_types::{
    resource_access::{AccessPurpose, ResourceCapability, ResourceTarget},
    AgentId, Caller,
};

use crate::CallerContext;

pub use cma_sandbox_domain::capacity_recovery::CapacityRecoveryDisposition;

/// This observation never claims certified source evidence or recovery success.
/// The original request and runtime/home/input identities stay internal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapacityRecoveryPreflight {
    pub agent_id: AgentId,
    pub disposition: CapacityRecoveryDisposition,
    pub observed_revision: u64,
    pub through_seq: u64,
    pub evaluated_at: String,
}

/// The access service supplies a current, fenced view of the four aggregate records.
#[async_trait::async_trait]
pub trait PreflightAccess: Send + Sync {
    type Authorized: Send + Sync;
    type Evidence: Send;
    type Error: Send;

    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authorized, Self::Error>;

    async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<Self::Authorized, Self::Error>;

    async fn current_evidence(
        &self,
        authorized: &Self::Authorized,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Evidence, Self::Error>;

    fn classify(evidence: Self::Evidence) -> Result<CapacityRecoveryPreflight, Self::Error>;
    fn require(
        authorized: &Self::Authorized,
        capability: ResourceCapability,
    ) -> Result<(), Self::Error>;
}

pub struct CapacityRecoveryPreflightService<A> {
    access: Arc<A>,
}

impl<A: PreflightAccess> CapacityRecoveryPreflightService<A> {
    // formal: no decision — Retain the supplied access authority.
    pub fn new(access: Arc<A>) -> Self {
        Self { access }
    }

    /// Disabled or missing admission gates still permit an authorized dry-run.
    // formal: blocked — Authorize personal Agent operation before reading recovery metadata. | ordered preflight | The PreflightAccess::authorize_personal async trait supplies authority for the Agent. Exact handoff of the Agent, capability and authority to the evidence read is open. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    pub async fn read(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        let authorized = self
            .access
            .authorize_personal(caller, &target, ResourceCapability::OperateAgent)
            .await?;
        self.finish(authorized, target).await
    }

    // formal: blocked — Authorize a read using the supplied existing request custody. | ordered preflight | The PreflightAccess::authorize async trait supplies authority for the current custody. Exact handoff of the caller, credential, Agent, capability and read purpose is open. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    pub async fn read_authorized(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        let authorized = self
            .access
            .authorize(
                context,
                credential,
                &target,
                ResourceCapability::OperateAgent,
                AccessPurpose::Read,
            )
            .await?;
        self.finish(authorized, target).await
    }

    // formal: blocked — Obtain a current snapshot, classify it, then recheck the held authorization. | ordered preflight | The PreflightAccess async trait supplies current evidence. recheck_retained proves classification refusal before the final check and the exact classified result on success. The authority and evidence handoff across the port remains open. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    async fn finish(
        &self,
        authorized: A::Authorized,
        target: ResourceTarget,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let evidence = self
            .access
            .current_evidence(&authorized, &target, ResourceCapability::OperateAgent)
            .await?;
        crate::rules::recheck_retained(A::classify(evidence), || {
            A::require(&authorized, ResourceCapability::OperateAgent)
        })
    }
}
