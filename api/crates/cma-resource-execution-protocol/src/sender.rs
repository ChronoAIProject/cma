//! Stop evidence for one logical Event Gateway provider operation.
use serde::{Deserialize, Serialize};

use super::{
    rules, Digest, EffectJournalV1, Generation, GrantKey, OpaqueId, ProtocolResult, RevocationKeyV1,
};

pub(crate) mod decisions;
pub(crate) mod original_key;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SenderIdentityV1 {
    pub instance: OpaqueId,
    pub incarnation: Digest,
    pub boot: OpaqueId,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ChannelOwnerKindV1 {
    Person,
    Organization,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ChannelAuthorityV1 {
    pub issuer: Digest,
    pub record_incarnation: Digest,
    pub owner_kind: ChannelOwnerKindV1,
    pub owner_subject: Digest,
    pub generation: Generation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum SenderBasisV1 {
    Owner {},
    Share { grant: GrantKey },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum SenderClosingV1 {
    Channel {
        operation_id: Digest,
        authority: ChannelAuthorityV1,
        watermark: Generation,
    },
    Share {
        revocation: RevocationKeyV1,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SenderStopRequestV1 {
    pub protocol: u32,
    pub registration: Digest,
    pub sender: SenderIdentityV1,
    pub closing: SenderClosingV1,
    pub channel: ChannelAuthorityV1,
    pub basis: SenderBasisV1,
    pub source_consumer: Digest,
    pub custody: Digest,
    pub origin: Digest,
    pub credential_config: Digest,
    pub target: Digest,
    pub effect_id: OpaqueId,
    pub request_digest: Digest,
}

impl SenderStopRequestV1 {
    // formal: core — Validate version and any grant revisions before selecting the exact closing watermark. | wire binding | Carry the basis and closing variants unchanged. The equality callbacks compare the whole authority or grant family. | sender::decisions::check_request_closing
    fn closing_watermark(&self) -> ProtocolResult<Generation> {
        let grant = match &self.basis {
            SenderBasisV1::Owner {} => None,
            SenderBasisV1::Share { grant } => Some(decisions::ClosingGrant {
                family: &grant.family,
                share_revision: grant.share_revision.get(),
                policy_revision: grant.policy_revision.get(),
            }),
        };
        let binding = match &self.closing {
            SenderClosingV1::Channel {
                authority,
                watermark,
                ..
            } => rules::ClosingBinding::Channel {
                authority,
                watermark: *watermark,
            },
            SenderClosingV1::Share { revocation } => rules::ClosingBinding::Share {
                family: &revocation.family,
                watermark: revocation.watermark,
            },
        };
        decisions::check_request_closing(
            self.protocol,
            grant,
            binding,
            |authority| authority == &self.channel,
            |revoked, granted| revoked == granted,
        )
    }

    // formal: core — Refuse a sender mismatch before a retained request mismatch, then return the closing validation result. | wire binding | Supply the exact sender comparison and defer whole-request equality and closing validation to their respective steps. | rules::check_request_evidence
    pub fn validate_for(
        &self,
        expected: &Self,
        authenticated_sender: &SenderIdentityV1,
    ) -> ProtocolResult<Generation> {
        rules::check_request_evidence(
            decisions::same_sender(&self.sender, authenticated_sender),
            || self == expected,
            || self.closing_watermark(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SenderStopReceiptV1 {
    pub protocol: u32,
    pub request: SenderStopRequestV1,
    pub durable_watermark: Generation,
    pub barrier_sequence: Generation,
    pub stop_sequence: Generation,
    pub submitters_closed: bool,
    pub effects: EffectJournalV1,
}

impl SenderStopReceiptV1 {
    /// Check evidence against the original request, retained barrier and sender
    /// identity obtained from authenticated transport.
    // formal: core — Check receipt version, request, journal bounds, fence and complete journal equality in order. | wire binding | Borrow the entire journal and check the nested request with the original arguments when the core asks for it. | sender::decisions::check_stop_receipt
    pub fn validate_for(
        &self,
        expected: &SenderStopRequestV1,
        authenticated_sender: &SenderIdentityV1,
        barrier_sequence: Generation,
        effects: &EffectJournalV1,
    ) -> ProtocolResult<()> {
        decisions::check_stop_receipt(&self.evidence(), barrier_sequence, effects, |request| {
            request.validate_for(expected, authenticated_sender)
        })
    }

    /// Compare against the original receipt after validating both bindings.
    // formal: core — Compare every receipt field, including the complete request and journal. | wire binding | Pass every scalar and the full journal to the comparator, with deferred structural equality of the whole request. | sender::decisions::same_stop_receipt
    pub fn is_exact_replay_of(&self, original: &Self) -> bool {
        decisions::same_stop_receipt(
            &self.evidence(),
            &original.evidence(),
            |request, retained| request == retained,
        )
    }

    // formal: no decision — Borrow the complete request and journal and carry all scalar receipt fields unchanged.
    fn evidence(&self) -> decisions::ReceiptEvidence<'_, SenderStopRequestV1> {
        let Self {
            protocol,
            request,
            durable_watermark,
            barrier_sequence,
            stop_sequence,
            submitters_closed,
            effects,
        } = self;
        decisions::ReceiptEvidence {
            protocol: *protocol,
            request,
            durable_watermark: *durable_watermark,
            barrier_sequence: *barrier_sequence,
            stop_sequence: *stop_sequence,
            submitters_closed: *submitters_closed,
            effects,
        }
    }
}
