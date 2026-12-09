use serde::{Deserialize, Serialize};

use super::{ProtocolError, ProtocolResult};
pub use cma_resource_execution_protocol::{
    Digest, Generation, GrantFamilyKey, GrantKey, OpaqueId, ProtectedCapability,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExecutionBasisV1 {
    Share {
        grant: GrantKey,
    },
    Independent {
        authority: IndependentAuthorityV1,
        owner: Digest,
        actor: Digest,
        target_ancestry: Digest,
        capability: ProtectedCapability,
    },
    IndependentOwner {
        owner: Digest,
        actor: Digest,
        target_ancestry: Digest,
        capability: ProtectedCapability,
    },
}

/// Separate provenance keeps operator, organization and binding authority from
/// being replayed as personal ownership. These values are proof identity only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IndependentAuthorityV1 {
    GlobalOperator,
    OwningOrganization {
        issuer: Digest,
        organization: Digest,
        role: Digest,
    },
    ExternalBinding {
        binding: Digest,
        generation: Generation,
    },
}

impl ExecutionBasisV1 {
    pub fn capability(&self) -> ProtectedCapability {
        match self {
            Self::Share { grant } => grant.capability,
            Self::IndependentOwner { capability, .. } | Self::Independent { capability, .. } => {
                *capability
            }
        }
    }

    pub fn validate(&self) -> ProtocolResult<()> {
        if let Self::Share { grant } = self {
            if grant.share_revision > grant.policy_revision {
                return Err(ProtocolError::InvalidIdentity);
            }
        }
        Ok(())
    }

    pub fn family(&self) -> Option<&GrantFamilyKey> {
        match self {
            Self::Share { grant } => Some(&grant.family),
            Self::IndependentOwner { .. } | Self::Independent { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiverKind {
    Runtime,
    ReleaseProducer,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverKey {
    pub kind: ReceiverKind,
    pub instance: OpaqueId,
    pub incarnation: Digest,
    pub boot: OpaqueId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionKey {
    pub command_id: OpaqueId,
    pub command_fingerprint: Digest,
    pub dispatch_sequence: Generation,
    pub prompt_id: OpaqueId,
    pub turn_id: OpaqueId,
    pub agent_id: OpaqueId,
    pub receiver: ReceiverKey,
    pub attempt: Generation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseKey {
    pub response_id: OpaqueId,
    pub content_fingerprint: Digest,
    pub receiver: ReceiverKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MemberKey {
    Execution { execution: ExecutionKey },
    Release { release: ReleaseKey },
}

impl MemberKey {
    pub fn receiver(&self) -> &ReceiverKey {
        match self {
            Self::Execution { execution } => &execution.receiver,
            Self::Release { release } => &release.receiver,
        }
    }

    pub fn validate(&self) -> ProtocolResult<()> {
        let expected = match self {
            Self::Execution { .. } => ReceiverKind::Runtime,
            Self::Release { .. } => ReceiverKind::ReleaseProducer,
        };
        if self.receiver().kind != expected {
            return Err(ProtocolError::AudienceMismatch);
        }
        Ok(())
    }
}
