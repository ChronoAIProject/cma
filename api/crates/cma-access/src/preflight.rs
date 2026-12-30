//! Authorized metadata-only dry-run. No log access, admission or runtime calls.
use std::sync::Arc;

use serde::{ser::SerializeStruct, Serialize, Serializer};

use cma_types::{
    resource_access::{AccessPurpose, ResourceCapability, ResourceTarget},
    AgentId, Caller,
};

use crate::CallerContext;

pub use cma_sandbox_domain::capacity_recovery::CapacityRecoveryDisposition;

/// This observation never claims certified source evidence or recovery success.
/// The original request and runtime/home/input identities stay internal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapacityRecoveryPreflight {
    pub agent_id: AgentId,
    pub disposition: CapacityRecoveryDisposition,
    pub observed_revision: u64,
    pub through_seq: u64,
    pub evaluated_at: String,
}

impl Serialize for CapacityRecoveryPreflight {
    // formal: blocked — Write the exact preflight wire fields. | Serde | SerializeStruct dispatches each original field in order, using the text of the transparent AgentId. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut record = serializer.serialize_struct("CapacityRecoveryPreflight", 5)?;
        record.serialize_field("agent_id", self.agent_id.as_str())?;
        record.serialize_field("disposition", &self.disposition)?;
        record.serialize_field("observed_revision", &self.observed_revision)?;
        record.serialize_field("through_seq", &self.through_seq)?;
        record.serialize_field("evaluated_at", &self.evaluated_at)?;
        record.end()
    }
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
    // formal: blocked — Authorize personal Agent operation before reading recovery metadata. | ordered preflight | PreflightAccess::authorize_personal is an async trait call. An opening refusal stops the read. preflight_target selects the exact Agent and OperateAgent for both authorization and the evidence read. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    pub async fn read(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let (target, capability, _) =
            crate::rules::preflight_target::<std::time::SystemTime>(id.clone());
        let authorized = self
            .access
            .authorize_personal(caller, &target, capability)
            .await?;
        self.finish(authorized, target, capability).await
    }

    // formal: blocked — Authorize a read using the supplied existing request custody. | ordered preflight | PreflightAccess::authorize is an async trait call. An opening refusal stops the read. preflight_target selects the exact Agent and OperateAgent for both authorization and the evidence read. | preflight::preflight_forwards_request_custody_and_refuses_before_reading_evidence
    pub async fn read_authorized(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        id: &AgentId,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let (target, capability, purpose) = crate::rules::preflight_target(id.clone());
        let authorized = self
            .access
            .authorize(context, credential, &target, capability, purpose)
            .await?;
        self.finish(authorized, target, capability).await
    }

    // formal: blocked — Obtain a current snapshot, classify it, then recheck the held authorization. | ordered preflight | PreflightAccess::current_evidence is an async trait call. The read and final check share the retained authority and capability. recheck_retained proves classification refusal before the final check and the exact classified result on success. | preflight::preflight_checks_opening_then_evidence_then_final_authority_and_keeps_wire_fields
    async fn finish(
        &self,
        authorized: A::Authorized,
        target: ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<CapacityRecoveryPreflight, A::Error> {
        let evidence = self
            .access
            .current_evidence(&authorized, &target, capability)
            .await?;
        crate::rules::recheck_retained(A::classify(evidence), || {
            A::require(&authorized, capability)
        })
    }
}
