use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_identity_spec.rs");

use super::{ProtocolError, ProtocolResult};
pub use cma_resource_execution_protocol::{
    Digest, Generation, GrantFamilyKey, GrantKey, OpaqueId, ProtectedCapability,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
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
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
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
    // Rule — Return the capability held by the exact authority variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == basis_capability_rule(self)))]
    pub fn capability(&self) -> ProtectedCapability {
        match self {
            Self::Share { grant } => grant.capability,
            Self::IndependentOwner { capability, .. } | Self::Independent { capability, .. } => {
                *capability
            }
        }
    }

    // Rule — Require the Share revision no later than policy revision and accept other authority variants.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == execution_basis_validation_rule(self)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        let revisions = match self {
            Self::Share { grant } => {
                Some((grant.share_revision.get(), grant.policy_revision.get()))
            }
            Self::IndependentOwner { .. } | Self::Independent { .. } => None,
        };
        super::input_checks::validate_share_revisions(revisions, ProtocolError::InvalidIdentity)
    }

    // Rule — Return the exact grant family for share authority only.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == basis_family_rule(self)))]
    pub fn family(&self) -> Option<&GrantFamilyKey> {
        match self {
            Self::Share { grant } => Some(&grant.family),
            Self::IndependentOwner { .. } | Self::Independent { .. } => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ReceiverKind {
    Runtime,
    ReleaseProducer,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReceiverKey {
    pub kind: ReceiverKind,
    pub instance: OpaqueId,
    pub incarnation: Digest,
    pub boot: OpaqueId,
}

impl ReceiverKey {
    // Rule — Match every receiver identity field, including its audience and current boot.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_keys_match(self, other)))]
    pub fn same_receiver(&self, other: &Self) -> bool {
        matches!(
            (self.kind, other.kind),
            (ReceiverKind::Runtime, ReceiverKind::Runtime)
                | (ReceiverKind::ReleaseProducer, ReceiverKind::ReleaseProducer)
        ) && self.instance.as_str() == other.instance.as_str()
            && self.incarnation.as_str() == other.incarnation.as_str()
            && self.boot.as_str() == other.boot.as_str()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReleaseKey {
    pub response_id: OpaqueId,
    pub content_fingerprint: Digest,
    pub receiver: ReceiverKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum MemberKey {
    Execution { execution: ExecutionKey },
    Release { release: ReleaseKey },
}

impl MemberKey {
    // Rule — Select the receiver carried by the exact member variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == member_receiver_rule(self)))]
    pub fn receiver(&self) -> &ReceiverKey {
        match self {
            Self::Execution { execution } => &execution.receiver,
            Self::Release { release } => &release.receiver,
        }
    }

    // Rule — Require Runtime for execution members and ReleaseProducer for release members.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == member_identity_rule(self)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        super::input_checks::validate_member_audience(
            matches!(self, Self::Execution { .. }),
            matches!(self.receiver().kind, ReceiverKind::Runtime),
            ProtocolError::AudienceMismatch,
        )
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ExecutionBasisV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ExecutionBasisV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for IndependentAuthorityV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for IndependentAuthorityV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReceiverKind { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReceiverKind { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReceiverKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReceiverKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ExecutionKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ExecutionKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleaseKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleaseKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for MemberKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for MemberKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
