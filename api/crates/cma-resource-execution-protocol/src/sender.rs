//! Stop evidence for one logical Event Gateway provider operation.
use serde::{Deserialize, Serialize};

use super::{
    rules, Digest, EffectJournalV1, Generation, GrantKey, OpaqueId, ProtocolResult, RevocationKeyV1,
};

pub(crate) mod binding;
pub(crate) mod decisions;
pub(crate) mod original_key;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sender_spec.rs");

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    // Rule — Establish authenticated sender and exact retained request equality before accepting the closing watermark.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures validate_request_rule(self, expected, authenticated_sender, r)))]
    pub fn validate_for(
        &self,
        expected: &Self,
        authenticated_sender: &SenderIdentityV1,
    ) -> ProtocolResult<Generation> {
        rules::check_request_evidence(
            decisions::same_sender(&self.sender, authenticated_sender),
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures sender_request_rule(self, expected, r)))]
            || binding::same_request(self, expected),
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures request_closing_rule(self, r)))]
            || -> ProtocolResult<Generation> { binding::closing_watermark(self) },
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    // Rule — Require supported receipt version, an exact admitted request and the retained barrier and effect evidence.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures validate_receipt_rule(self, expected, authenticated_sender, barrier_sequence, effects, r)))]
    pub fn validate_for(
        &self,
        expected: &SenderStopRequestV1,
        authenticated_sender: &SenderIdentityV1,
        barrier_sequence: Generation,
        effects: &EffectJournalV1,
    ) -> ProtocolResult<()> {
        decisions::check_stop_receipt(
            &binding::evidence(self),
            barrier_sequence,
            effects,
            #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures validate_request_rule(request, expected, authenticated_sender, r)))]
            |request| -> ProtocolResult<Generation> {
                request.validate_for(expected, authenticated_sender)
            },
        )
    }

    /// Compare against the original receipt after validating both bindings.
    // Rule — An exact replay agrees on every receipt, request and journal field.
    #[expect(
        clippy::redundant_closure,
        reason = "Verus attaches the request equality contract to the closure"
    )]
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures receipt_replay_rule(self, original, r)))]
    pub fn is_exact_replay_of(&self, original: &Self) -> bool {
        decisions::same_stop_receipt(
            &binding::evidence(self),
            &binding::evidence(original),
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures sender_request_rule(request, retained, r)))]
            |request, retained| binding::same_request(request, retained),
        )
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SenderIdentityV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SenderIdentityV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ChannelOwnerKindV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ChannelOwnerKindV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ChannelAuthorityV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ChannelAuthorityV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SenderBasisV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SenderBasisV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SenderClosingV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SenderClosingV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SenderStopRequestV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SenderStopRequestV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SenderStopReceiptV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SenderStopReceiptV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
