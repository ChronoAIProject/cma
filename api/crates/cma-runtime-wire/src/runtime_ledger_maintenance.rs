//! Private authenticated ledger bindings. A valid binding is not maintenance authority.

use crate::byte_sink::{append_u64, field_u64, ByteSink};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

mod conditions;

#[cfg(verus_keep_ghost)]
include!("runtime_ledger_binding_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEDGER_BINDING_FORMAT: &str = "runtime-ledger-binding-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEDGER_BINDING_BYTES: usize = 8 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerSourceFormatV1 {
    V1,
    V2,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "LedgerSourceFormatV1", rename_all = "lowercase")]
enum LedgerSourceFormatEncoding {
    V1,
    V2,
}

impl Serialize for LedgerSourceFormatV1 {
    // formal: blocked — Serialize the corresponding v1 or v2 source-format label. | Serde boundary | Serde owns variant serialization. | wire_workspace::binding_decoder_and_refusal_precedence_are_stable
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let encoded = match self {
            Self::V1 => LedgerSourceFormatEncoding::V1,
            Self::V2 => LedgerSourceFormatEncoding::V2,
        };
        encoded.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LedgerSourceFormatV1 {
    // formal: blocked — Decode the exact retained source-format spellings. | Serde boundary | Serde owns the decoder for the two retained enum labels. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        LedgerSourceFormatEncoding::deserialize(deserializer).map(|encoded| match encoded {
            LedgerSourceFormatEncoding::V1 => Self::V1,
            LedgerSourceFormatEncoding::V2 => Self::V2,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
pub struct LedgerBindingV1 {
    pub format: String,
    pub sandbox_id: String,
    pub home_identity: String,
    pub generation: u64,
    pub boot_id: String,
    pub roots_sha256: String,
    pub source_format: LedgerSourceFormatV1,
    pub archive_id: String,
    pub maintenance_id: String,
    pub maintenance_epoch: u64,
    pub sandbox_revision: u64,
    pub candidate_sha256: String,
    pub recovery_sha256: String,
    pub exclusion_receipt_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename = "LedgerBindingV1", deny_unknown_fields)]
struct LedgerBindingEncoding {
    #[serde(deserialize_with = "format")]
    pub format: String,
    #[serde(deserialize_with = "identity")]
    pub sandbox_id: String,
    #[serde(deserialize_with = "home")]
    pub home_identity: String,
    #[serde(deserialize_with = "positive")]
    pub generation: u64,
    #[serde(deserialize_with = "boot")]
    pub boot_id: String,
    #[serde(deserialize_with = "digest")]
    pub roots_sha256: String,
    pub source_format: LedgerSourceFormatV1,
    #[serde(deserialize_with = "archive")]
    pub archive_id: String,
    #[serde(deserialize_with = "identity")]
    pub maintenance_id: String,
    #[serde(deserialize_with = "positive")]
    pub maintenance_epoch: u64,
    #[serde(deserialize_with = "positive")]
    pub sandbox_revision: u64,
    #[serde(deserialize_with = "digest")]
    pub candidate_sha256: String,
    #[serde(deserialize_with = "digest")]
    pub recovery_sha256: String,
    #[serde(deserialize_with = "digest")]
    pub exclusion_receipt_sha256: String,
}

#[derive(Serialize)]
#[serde(rename = "LedgerBindingV1", deny_unknown_fields)]
struct LedgerBindingEncodingRef<'a> {
    #[serde(deserialize_with = "format")]
    pub format: &'a String,
    #[serde(deserialize_with = "identity")]
    pub sandbox_id: &'a String,
    #[serde(deserialize_with = "home")]
    pub home_identity: &'a String,
    #[serde(deserialize_with = "positive")]
    pub generation: &'a u64,
    #[serde(deserialize_with = "boot")]
    pub boot_id: &'a String,
    #[serde(deserialize_with = "digest")]
    pub roots_sha256: &'a String,
    pub source_format: &'a LedgerSourceFormatV1,
    #[serde(deserialize_with = "archive")]
    pub archive_id: &'a String,
    #[serde(deserialize_with = "identity")]
    pub maintenance_id: &'a String,
    #[serde(deserialize_with = "positive")]
    pub maintenance_epoch: &'a u64,
    #[serde(deserialize_with = "positive")]
    pub sandbox_revision: &'a u64,
    #[serde(deserialize_with = "digest")]
    pub candidate_sha256: &'a String,
    #[serde(deserialize_with = "digest")]
    pub recovery_sha256: &'a String,
    #[serde(deserialize_with = "digest")]
    pub exclusion_receipt_sha256: &'a String,
}

impl Serialize for LedgerBindingV1 {
    // formal: blocked — Emit binding fields in retained wire order. | Serde boundary | Serde owns field serialization. | wire_workspace::binding_decoder_and_refusal_precedence_are_stable
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LedgerBindingEncodingRef {
            format: &self.format,
            sandbox_id: &self.sandbox_id,
            home_identity: &self.home_identity,
            generation: &self.generation,
            boot_id: &self.boot_id,
            roots_sha256: &self.roots_sha256,
            source_format: &self.source_format,
            archive_id: &self.archive_id,
            maintenance_id: &self.maintenance_id,
            maintenance_epoch: &self.maintenance_epoch,
            sandbox_revision: &self.sandbox_revision,
            candidate_sha256: &self.candidate_sha256,
            recovery_sha256: &self.recovery_sha256,
            exclusion_receipt_sha256: &self.exclusion_receipt_sha256,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LedgerBindingV1 {
    // formal: blocked — Decode the stored binding with its retained field rules. | Serde boundary | Serde owns field selection and calls the checked per-field validators. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = LedgerBindingEncoding::deserialize(deserializer)?;
        Ok(Self {
            format: value.format,
            sandbox_id: value.sandbox_id,
            home_identity: value.home_identity,
            generation: value.generation,
            boot_id: value.boot_id,
            roots_sha256: value.roots_sha256,
            source_format: value.source_format,
            archive_id: value.archive_id,
            maintenance_id: value.maintenance_id,
            maintenance_epoch: value.maintenance_epoch,
            sandbox_revision: value.sandbox_revision,
            candidate_sha256: value.candidate_sha256,
            recovery_sha256: value.recovery_sha256,
            exclusion_receipt_sha256: value.exclusion_receipt_sha256,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum LedgerBindingRefusal {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("ledger binding exceeds the supported byte bound")
    )]
    Oversized,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("ledger binding schema or evidence is invalid")
    )]
    InvalidEvidence,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("ledger binding differs from the accepted binding")
    )]
    BindingChanged,
}

impl LedgerBindingV1 {
    /// Revalidate in-process values too: wire fields are public for the frozen contract.
    // Rule — Check each retained binding field against its own grammar and bound.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ledger_binding_rule(self)))]
    pub fn validate(&self) -> Result<(), LedgerBindingRefusal> {
        conditions::validate_binding(conditions::BindingFields {
            format: self.format.as_str(),
            sandbox_id: self.sandbox_id.as_str(),
            home_identity: self.home_identity.as_str(),
            generation: self.generation,
            boot_id: self.boot_id.as_str(),
            roots_sha256: self.roots_sha256.as_str(),
            archive_id: self.archive_id.as_str(),
            maintenance_id: self.maintenance_id.as_str(),
            maintenance_epoch: self.maintenance_epoch,
            sandbox_revision: self.sandbox_revision,
            candidate_sha256: self.candidate_sha256.as_str(),
            recovery_sha256: self.recovery_sha256.as_str(),
            exclusion_receipt_sha256: self.exclusion_receipt_sha256.as_str(),
        })
    }

    // Rule — Invalid evidence in either binding wins over a difference between valid bindings.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ledger_binding_comparison_rule(self, accepted)))]
    pub fn validate_for(&self, accepted: &Self) -> Result<(), LedgerBindingRefusal> {
        self.validate()?;
        accepted.validate()?;
        let same = matches!(
            (self.source_format, accepted.source_format),
            (LedgerSourceFormatV1::V1, LedgerSourceFormatV1::V1)
                | (LedgerSourceFormatV1::V2, LedgerSourceFormatV1::V2)
        ) && self.format.as_str() == accepted.format.as_str()
            && self.sandbox_id.as_str() == accepted.sandbox_id.as_str()
            && self.home_identity.as_str() == accepted.home_identity.as_str()
            && self.generation == accepted.generation
            && self.boot_id.as_str() == accepted.boot_id.as_str()
            && self.roots_sha256.as_str() == accepted.roots_sha256.as_str()
            && self.archive_id.as_str() == accepted.archive_id.as_str()
            && self.maintenance_id.as_str() == accepted.maintenance_id.as_str()
            && self.maintenance_epoch == accepted.maintenance_epoch
            && self.sandbox_revision == accepted.sandbox_revision
            && self.candidate_sha256.as_str() == accepted.candidate_sha256.as_str()
            && self.recovery_sha256.as_str() == accepted.recovery_sha256.as_str()
            && self.exclusion_receipt_sha256.as_str() == accepted.exclusion_receipt_sha256.as_str();
        if same {
            Ok(())
        } else {
            Err(LedgerBindingRefusal::BindingChanged)
        }
    }

    /// Structured identity only. This is deliberately NOT the artifact byte hash.
    // formal: core — Verify the binding before hashing its proved structured frame through sha2. | runtime_ledger_maintenance::LedgerBindingV1::validate
    pub fn binding_sha256(&self) -> Result<String, LedgerBindingRefusal> {
        self.validate()?;
        Ok(self.identity_hash())
    }

    // formal: core — Stream the proved binding frame through sha2. | runtime_ledger_maintenance::binding_encoding::encode_binding
    fn identity_hash(&self) -> String {
        let mut hash = Sha256::new();
        binding_encoding::encode_binding(self, &mut hash);
        crate::byte_sink::digest_hex(&hash.finalize().into())
    }
}

impl std::fmt::Debug for LedgerBindingV1 {
    // formal: core — Render only the structured binding digest. | formatting | The core writes its complete hash input. sha2 and std::fmt supply the hash and format the output. | runtime_ledger_maintenance::binding_encoding::encode_binding
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerBindingV1")
            .field("binding_sha256", &self.identity_hash())
            .finish()
    }
}

/// Retains the original artifact. Persistence must store these bytes before effects.
/// Parsing/holding this value does not itself persist or authenticate anything.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct LedgerBindingArtifactV1 {
    bytes: Vec<u8>,
    bytes_sha256: String,
    binding: LedgerBindingV1,
}

impl LedgerBindingArtifactV1 {
    // formal: core — Decode the artifact and enforce its exact agreement with the accepted binding. | runtime_ledger_maintenance::artifact_rules::require_accepted
    pub fn parse_for(
        bytes: &[u8],
        accepted: &LedgerBindingV1,
    ) -> Result<Self, LedgerBindingRefusal> {
        artifact_rules::require_accepted(Self::parse(bytes), accepted)
    }

    // formal: core — Check the byte limit before serde_json decoding, then retain validated original evidence with the SHA-256 observation. | runtime_ledger_maintenance::artifact_rules::from_observed
    pub fn parse(bytes: &[u8]) -> Result<Self, LedgerBindingRefusal> {
        artifact_rules::check_artifact_size(bytes.len())?;
        let binding: LedgerBindingV1 =
            serde_json::from_slice(bytes).map_err(|_| LedgerBindingRefusal::InvalidEvidence)?;
        binding.validate()?;
        Ok(artifact_rules::from_observed(
            bytes.to_vec(),
            binding,
            crate::byte_sink::digest_hex(&Sha256::digest(bytes).into()),
        ))
    }

    // Rule — Borrow the complete retained artifact bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_original_bytes(self, result)))]
    pub fn original_bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }

    // Rule — Borrow the complete retained artifact byte digest text.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_digest_text(self, result)))]
    pub fn bytes_sha256(&self) -> &str {
        self.bytes_sha256.as_str()
    }

    // formal: no decision — Borrow the exact retained artifact field.
    pub fn binding(&self) -> &LedgerBindingV1 {
        &self.binding
    }
}

impl std::fmt::Debug for LedgerBindingArtifactV1 {
    // formal: blocked — Render the byte count and byte digest without the artifact data. | formatting | std::fmt owns debug-struct formatting and writes. | wire_workspace::binding_decoder_and_refusal_precedence_are_stable
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerBindingArtifactV1")
            .field("bytes", &self.bytes.len())
            .field("bytes_sha256", &self.bytes_sha256)
            .finish()
    }
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_hex_spec.rs");

pub(crate) use ledger_hex::lower_hex;

// Rule — Accept exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ledger_hex_sha256_rule(value.spec_bytes())))]
pub fn valid_sha256(value: &str) -> bool {
    lower_hex(value, 64)
}

// Rule — Every supplied receipt digest must be canonical; an absent receipt has no digest.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures ledger_receipt_digests_rule(values@, accepted)))]
pub fn ledger_receipt_digests_valid(values: &[Option<&str>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            forall |i: int| 0 <= i < index ==> ledger_receipt_digest_valid(#[trigger] values@[i]),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        if let Some(text) = values[index] {
            if !valid_sha256(text) {
                return false;
            }
        }
        index += 1;
    }
    true
}

// Keep the arbitrary-width check private to the ledger. Only the verifier
// re-exports it for the independent client.
mod ledger_hex {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("ledger_hex_bytes_spec.rs");

    // Rule — Accept exactly size bytes, each an ASCII digit or lowercase a through f.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ledger_hex_rule(value.spec_bytes(), size)))]
    pub fn lower_hex(value: &str, size: usize) -> bool {
        let bytes = value.as_bytes();
        bytes.len() == size
            && bytes.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == (48 <= *byte <= 57 || 97 <= *byte <= 102)))]
                |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
            )
    }
}

// formal: core — Preserve the decoder failure or apply the exact lexical rule for this field. | runtime_ledger_maintenance::conditions::check_field
fn checked<'de, D: Deserializer<'de>>(
    deserializer: D,
    field: conditions::BindingTextField,
) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    conditions::check_field(&value, field).map_err(serde::de::Error::custom)?;
    Ok(value)
}

// formal: core — Decode the exact binding format label. | runtime_ledger_maintenance::conditions::check_field
fn format<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Format)
}

// formal: core — Decode a bounded identifier with no controls or edge whitespace. | runtime_ledger_maintenance::conditions::check_field
fn identity<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Identity)
}

// formal: core — Decode an exact 43-byte home identity. | runtime_ledger_maintenance::conditions::check_field
fn home<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Home)
}

// formal: core — Decode an exact 32-byte lowercase hexadecimal boot identifier. | runtime_ledger_maintenance::conditions::check_field
fn boot<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Boot)
}

// formal: core — Decode an exact 64-byte lowercase hexadecimal digest. | runtime_ledger_maintenance::conditions::check_field
fn digest<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Digest)
}

// formal: core — Decode the canonical spelling of a non-nil archive UUID. | runtime_ledger_maintenance::conditions::check_field
fn archive<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    checked(d, conditions::BindingTextField::Archive)
}

// formal: core — Preserve the number or reject zero with the fixed revision error. | runtime_ledger_maintenance::conditions::check_revision
fn positive<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    conditions::check_revision(u64::deserialize(d)?).map_err(serde::de::Error::custom)
}

#[cfg(test)]
#[path = "runtime_ledger_maintenance_tests.rs"]
mod tests;

mod artifact_rules {
    use super::*;
    // Rule — Preserve an artifact parse refusal before comparing the accepted binding.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_accepted_rule(parsed, accepted, result)))]
    pub fn require_accepted(
        parsed: Result<LedgerBindingArtifactV1, LedgerBindingRefusal>,
        accepted: &LedgerBindingV1,
    ) -> Result<LedgerBindingArtifactV1, LedgerBindingRefusal> {
        let artifact = parsed?;
        artifact.binding.validate_for(accepted)?;
        Ok(artifact)
    }

    // Rule — Exceeding the artifact byte limit produces the oversized refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == artifact_size_refusal_rule(length)))]
    pub fn check_artifact_size(length: usize) -> Result<(), LedgerBindingRefusal> {
        if conditions::binding_artifact_size_valid(length) {
            Ok(())
        } else {
            Err(LedgerBindingRefusal::Oversized)
        }
    }

    // Rule — Retain the supplied observation only for valid binding evidence and keep every original byte.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => requires ledger_binding_rule(&binding).is_ok(), ensures artifact_copy_rule(bytes@, binding, hash@, &result)))]
    pub fn from_observed(
        bytes: Vec<u8>,
        binding: LedgerBindingV1,
        hash: String,
    ) -> LedgerBindingArtifactV1 {
        LedgerBindingArtifactV1 {
            bytes,
            bytes_sha256: hash,
            binding,
        }
    }
}

mod binding_encoding {
    use super::*;

    // Rule — A numeric binding component has an eight-byte length (8), then the unsigned number in big endian.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures binding_number_rule(old(sink).written(), final(sink).written(), number)))]
    pub fn binding_number(number: u64, sink: &mut impl ByteSink) {
        append_u64(sink, 8);
        append_u64(sink, number);
    }

    // Rule — Encode the exact structured binding fields, source tag and framing version.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_binding_rule(old(sink).written(), final(sink).written(), binding)))]
    pub fn encode_binding(binding: &LedgerBindingV1, sink: &mut impl ByteSink) {
        encode_binding_header(binding, sink);
        encode_binding_scope(binding, sink);
        encode_binding_evidence(binding, sink);
    }

    // Rule — Write the binding domain, format, Sandbox/home identity, generation, boot and roots digest.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_binding_header_rule(old(sink).written(), final(sink).written(), binding)))]
    pub fn encode_binding_header(binding: &LedgerBindingV1, sink: &mut impl ByteSink) {
        sink.append(b"chrono.runtime.ledger.binding.v1\0");
        field_u64(sink, binding.format.as_str());
        field_u64(sink, binding.sandbox_id.as_str());
        field_u64(sink, binding.home_identity.as_str());
        binding_number(binding.generation, sink);
        field_u64(sink, binding.boot_id.as_str());
        field_u64(sink, binding.roots_sha256.as_str());
    }

    // Rule — Write source format, archive and maintenance identity with their exact revisions.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_binding_scope_rule(old(sink).written(), final(sink).written(), binding)))]
    pub fn encode_binding_scope(binding: &LedgerBindingV1, sink: &mut impl ByteSink) {
        match binding.source_format {
            LedgerSourceFormatV1::V1 => field_u64(sink, "v1"),
            LedgerSourceFormatV1::V2 => field_u64(sink, "v2"),
        }
        field_u64(sink, binding.archive_id.as_str());
        field_u64(sink, binding.maintenance_id.as_str());
        binding_number(binding.maintenance_epoch, sink);
        binding_number(binding.sandbox_revision, sink);
    }

    // Rule — Write candidate, recovery and exclusion digests followed by the fixed framing identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_binding_evidence_rule(old(sink).written(), final(sink).written(), binding)))]
    pub fn encode_binding_evidence(binding: &LedgerBindingV1, sink: &mut impl ByteSink) {
        field_u64(sink, binding.candidate_sha256.as_str());
        field_u64(sink, binding.recovery_sha256.as_str());
        field_u64(sink, binding.exclusion_receipt_sha256.as_str());
        field_u64(sink, "length-prefixed-be-v1");
    }
}
