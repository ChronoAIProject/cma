//! Additive resource execution protocol. Decoded messages are untrusted data;
//! manager ownership and a current committed registration remain independent
//! prerequisites. Legacy owner messages and command DTOs are unchanged.

use serde::{Deserialize, Serialize};

use super::{
    version, Digest, ExecutionBasisV1, ExecutionKey, ExecutionOperation, Generation, MemberKey,
    OpaqueId, ProtocolError, ProtocolResult, ReceiverChallengeV1,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagerKey {
    pub instance: OpaqueId,
    pub epoch: Generation,
    pub agent_id: OpaqueId,
}

impl ManagerKey {
    pub fn matches_owner(&self, owner: &crate::owner_protocol::TransportOwner) -> bool {
        owner.validate().is_ok()
            && self.instance.as_str() == owner.instance_id
            && self.epoch.get() == owner.epoch
            && self.agent_id.as_str() == owner.agent_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ExecutionTicketV1 {
    pub protocol: u32,
    pub execution: ExecutionKey,
    pub basis: ExecutionBasisV1,
    pub operation: ExecutionOperation,
    pub input_digest: Digest,
    pub manager: ManagerKey,
    pub challenge: ReceiverChallengeV1,
    pub nonce: OpaqueId,
    pub registration: Digest,
}

impl ExecutionTicketV1 {
    pub fn validate(&self) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.challenge.validate()?;
        MemberKey::Execution {
            execution: self.execution.clone(),
        }
        .validate()?;
        if self.execution.receiver != self.challenge.receiver
            || self.execution.agent_id != self.manager.agent_id
        {
            return Err(ProtocolError::AudienceMismatch);
        }
        self.basis.validate()?;
        if self.basis.capability() != self.operation.capability() {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }

    /// Structural matching after the control transport authenticates the
    /// owner. This does not consume a nonce or open a receiver's start gate.
    pub fn validate_for(
        &self,
        owner: &crate::owner_protocol::TransportOwner,
        execution: &ExecutionKey,
        input_digest: &Digest,
        tick_ms: u64,
    ) -> ProtocolResult<()> {
        self.validate()?;
        if !self.manager.matches_owner(owner)
            || &self.execution != execution
            || &self.input_digest != input_digest
        {
            return Err(ProtocolError::AudienceMismatch);
        }
        self.challenge.check_at(&execution.receiver, tick_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ContinuationV1 {
    pub protocol: u32,
    pub execution: ExecutionKey,
    pub registration: Digest,
    pub basis: ExecutionBasisV1,
    pub manager: ManagerKey,
    pub challenge: ReceiverChallengeV1,
    pub sequence: Generation,
}

impl ContinuationV1 {
    pub fn validate_for(&self, original: &ExecutionTicketV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        original.validate()?;
        self.challenge.validate()?;
        if self.execution != original.execution
            || self.registration != original.registration
            || self.basis != original.basis
            || self.challenge.receiver != original.execution.receiver
            || self.manager.agent_id != original.execution.agent_id
            || self.challenge.nonce == original.challenge.nonce
            || self.challenge.created_tick_ms <= original.challenge.created_tick_ms
            || self.challenge.deadline_tick_ms <= original.challenge.deadline_tick_ms
            || self.sequence.get() <= 1
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }

    /// A receiver compares against its retained last lease before consuming
    /// the next reply. An old response cannot refresh its own deadline.
    pub fn validate_after(&self, previous: &Self) -> ProtocolResult<()> {
        version(self.protocol)?;
        version(previous.protocol)?;
        self.challenge.validate()?;
        previous.challenge.validate()?;
        if self.execution != previous.execution
            || self.registration != previous.registration
            || self.basis != previous.basis
            || self.challenge.receiver != previous.challenge.receiver
            || self.sequence != previous.sequence.successor()?
            || self.challenge.nonce == previous.challenge.nonce
            || self.challenge.created_tick_ms <= previous.challenge.created_tick_ms
            || self.challenge.deadline_tick_ms <= previous.challenge.deadline_tick_ms
            || self.manager.agent_id != self.execution.agent_id
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}
