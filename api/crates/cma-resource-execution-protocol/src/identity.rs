use std::fmt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("getters_spec.rs");
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

use serde::{de::Visitor, Deserialize, Deserializer, Serialize};

use super::{rules, ProtocolError, ProtocolResult};

pub(crate) mod bytes {
    use super::{Digest, OpaqueId};

    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("identity_bytes_spec.rs");

    // Rule — Borrow the complete stored opaque identifier as UTF-8 bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures key_id_bytes_result(value, bytes)))]
    pub fn opaque_id(value: &OpaqueId) -> &[u8] {
        value.as_str().as_bytes()
    }

    // Rule — Borrow the complete stored digest as lowercase hexadecimal bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures key_digest_bytes_result(value, bytes)))]
    pub fn digest(value: &Digest) -> &[u8] {
        value.as_str().as_bytes()
    }
}

/// Opaque identifiers are bounded before the decoder copies them and never
/// appear in diagnostic formatting. They carry correlation, not authority.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpaqueId(String);

impl OpaqueId {
    // formal: core — Validate the original UTF-8 text before copying the complete identifier. | rules::check_opaque_text
    pub fn new(value: &str) -> ProtocolResult<Self> {
        let value = rules::check_opaque_text(value)?;
        Ok(Self(String::from(value)))
    }

    // Rule — Borrow the complete stored opaque identifier without changing its spelling.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opaque_id_as_str_rule(self, result)))]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for OpaqueId {
    // formal: core — Write the fixed redacted OpaqueId diagnostic. | formatting | The core selects the text and the boundary test checks the write and its result. | rules::diagnostic_text
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(rules::diagnostic_text(rules::Diagnostic::OpaqueIdDebug))
    }
}

impl Serialize for OpaqueId {
    // formal: core — Pass the complete opaque ID to serialize_str once and return its result unchanged. | serialization | The getter proves the payload. The boundary case checks serializer dispatch and both outcomes. | identity::OpaqueId::as_str
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for OpaqueId {
    // formal: core — Dispatch once through Serde's string primitive with the opaque ID visitor and return its outcome. | deserialization | The core selects the expectation text. The visitor checks the text and converts any refusal during dispatch. | rules::diagnostic_text
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor(rules::IdentityExpectation);
        impl Visitor<'_> for IdVisitor {
            type Value = OpaqueId;
            // formal: core — Write the complete supplied expectation for an unexpected wire type. | formatting | The core proves the formatter payload and the boundary checks the write and its result. | rules::IdentityExpectation::as_str
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.0.as_str())
            }
            // formal: core — Preserve the constructed identifier or convert its exact refusal through Serde's custom error callback. | rules::finish_identity_decode
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                rules::finish_identity_decode(Ok(OpaqueId::new(value)), E::custom)
            }
        }
        let expected = rules::diagnostic_text(rules::Diagnostic::OpaqueIdExpected);
        deserializer.deserialize_str(IdVisitor(rules::IdentityExpectation(expected)))
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Digest(String);

impl Digest {
    // formal: core — Validate the original digest text before copying the complete digest. | rules::check_digest_input
    pub fn new(value: &str) -> ProtocolResult<Self> {
        let value = rules::check_digest_input(value)?;
        Ok(Self(String::from(value)))
    }

    // Rule — Borrow the complete stored digest without changing its spelling.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_as_str_rule(self, result)))]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for Digest {
    // formal: core — Write the fixed redacted Digest diagnostic. | formatting | The core selects the text and the boundary test checks the write and its result. | rules::diagnostic_text
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(rules::diagnostic_text(rules::Diagnostic::DigestDebug))
    }
}

impl Serialize for Digest {
    // formal: core — Pass the complete digest to serialize_str once and return its result unchanged. | serialization | The getter proves the payload. The boundary case checks serializer dispatch and both outcomes. | identity::Digest::as_str
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Digest {
    // formal: core — Dispatch once through Serde's string primitive with the digest visitor and return its outcome. | deserialization | The core selects the expectation text. The visitor checks the text and converts any refusal during dispatch. | rules::diagnostic_text
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct DigestVisitor(rules::IdentityExpectation);
        impl Visitor<'_> for DigestVisitor {
            type Value = Digest;
            // formal: core — Write the complete supplied expectation for an unexpected wire type. | formatting | The core proves the formatter payload and the boundary checks the write and its result. | rules::IdentityExpectation::as_str
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.0.as_str())
            }
            // formal: core — Preserve the constructed digest or convert its exact refusal through Serde's custom error callback. | rules::finish_identity_decode
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                rules::finish_identity_decode(Ok(Digest::new(value)), E::custom)
            }
        }
        let expected = rules::diagnostic_text(rules::Diagnostic::DigestExpected);
        deserializer.deserialize_str(DigestVisitor(rules::IdentityExpectation(expected)))
    }
}

/// Generation zero is never authority. The upper bound matches Mongo's signed
/// integer representation, so a valid wire value can be persisted losslessly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Generation(u64);

impl Serialize for Generation {
    // formal: core — Pass the complete generation to serialize_u64 once and return its result unchanged. | serialization | The getter proves the payload. The boundary case checks serializer dispatch and both outcomes. | identity::Generation::get
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.get())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Generation {
    // Rule — Accept positive values that fit a signed 64-bit integer and retain the full value.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures generation_result(value, r)))]
    pub fn new(value: u64) -> ProtocolResult<Self> {
        if value == 0 || value > i64::MAX as u64 {
            return Err(ProtocolError::InvalidIdentity);
        }
        Ok(Self(value))
    }

    // Projection — Return the stored number unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures generation_value(self, r)))]
    pub fn get(self) -> u64 {
        self.0
    }

    // Rule — Advance once and check the result against the generation domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires generation_in_domain(self), ensures next_generation(self, r)))]
    pub fn successor(self) -> ProtocolResult<Self> {
        Self::new(self.0 + 1)
    }
}

impl<'de> Deserialize<'de> for Generation {
    // formal: core — Preserve a Serde unsigned decode error or apply the generation check and convert its exact refusal. | deserialization | The checked decoder validates the unsigned input and the result core preserves the payload and both error paths. | rules::check_decoded_generation
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        rules::finish_identity_decode(
            rules::check_decoded_generation(u64::deserialize(deserializer)),
            serde::de::Error::custom,
        )
    }
}

/// All recipients and descendants of one originating share collide here.
/// Policy revision, capability, actor and manager epoch belong only in proofs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GrantFamilyKey {
    pub origin: Digest,
    pub share_id: OpaqueId,
    pub generation: Generation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GrantKey {
    pub family: GrantFamilyKey,
    pub share_revision: Generation,
    pub target_ancestry: Digest,
    pub capability: ProtectedCapability,
    pub policy_revision: Generation,
    pub actor: Digest,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ProtectedCapability {
    ReadDetails,
    ReadHistory,
    ReadArtifacts,
    ReadFiles,
    Prompt,
    ResolveApproval,
    OperateAgent,
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GrantFamilyKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GrantFamilyKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GrantKey { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GrantKey { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ProtectedCapability { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ProtectedCapability { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
