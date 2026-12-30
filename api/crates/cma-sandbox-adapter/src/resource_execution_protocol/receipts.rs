use serde::{Deserialize, Serialize};

use super::*;
pub use cma_runtime_wire::resource_execution_protocol::receipts::{
    BarrierReceiptV1, BarrierRequestV1, EffectJournalV1, EffectOperationClass, EffectOutcome,
    NativeStartState, QuiescenceV1, ReleasePermitV1, ReleaseReceiptV1, RevocationKeyV1,
    StopEvidenceKind, StopReason, StopReceiptV1,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartObservationV1 {
    pub protocol: u32,
    pub execution: ExecutionKey,
    pub registration: Digest,
    pub nonce: OpaqueId,
    pub state: NativeStartState,
    pub sequence: Generation,
}

impl StartObservationV1 {
    pub fn validate_for(&self, ticket: &ExecutionTicketV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        ticket.validate()?;
        if self.execution != ticket.execution
            || self.registration != ticket.registration
            || self.nonce != ticket.nonce
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectIntentV1 {
    pub effect_id: OpaqueId,
    pub execution: ExecutionKey,
    pub registration: Digest,
    pub grant: ExecutionBasisV1,
    pub operation: EffectOperationClass,
    pub request_digest: Digest,
    pub provider_idempotency: Option<Digest>,
}

impl EffectIntentV1 {
    pub fn validate_for(&self, ticket: &ExecutionTicketV1) -> ProtocolResult<()> {
        ticket.validate()?;
        if self.execution != ticket.execution
            || self.registration != ticket.registration
            || self.grant != ticket.basis
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectPermissionV1 {
    pub protocol: u32,
    pub intent: EffectIntentV1,
    pub ledger_sequence: Generation,
    pub permission_id: Digest,
}

impl EffectPermissionV1 {
    pub fn validate_for(
        &self,
        intent: &EffectIntentV1,
        ticket: &ExecutionTicketV1,
    ) -> ProtocolResult<()> {
        version(self.protocol)?;
        intent.validate_for(ticket)?;
        if &self.intent != intent {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectObservationV1 {
    pub protocol: u32,
    pub permission_id: Digest,
    pub execution: ExecutionKey,
    pub effect_id: OpaqueId,
    pub sequence: Generation,
    pub outcome: EffectOutcome,
    pub evidence_digest: Digest,
}

impl EffectObservationV1 {
    pub fn validate_for(&self, permission: &EffectPermissionV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        version(permission.protocol)?;
        if self.permission_id != permission.permission_id
            || self.execution != permission.intent.execution
            || self.effect_id != permission.intent.effect_id
            || self.outcome == EffectOutcome::Prepared
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}
