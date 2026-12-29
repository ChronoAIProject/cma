//! Private authenticated ledger bindings. A valid binding is not maintenance authority.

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
    // formal: no decision — Serialize the fixed source-format variant.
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
    // formal: no decision — Send the binding fields through the generated serializer.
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
    // formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
    pub fn binding_sha256(&self) -> Result<String, LedgerBindingRefusal> {
        self.validate()?;
        Ok(self.identity_hash())
    }

    // formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
    fn identity_hash(&self) -> String {
        let generation = self.generation.to_be_bytes();
        let epoch = self.maintenance_epoch.to_be_bytes();
        let revision = self.sandbox_revision.to_be_bytes();
        let source: &[u8] = match self.source_format {
            LedgerSourceFormatV1::V1 => b"v1",
            LedgerSourceFormatV1::V2 => b"v2",
        };
        let parts: [&[u8]; 15] = [
            self.format.as_bytes(),
            self.sandbox_id.as_bytes(),
            self.home_identity.as_bytes(),
            &generation,
            self.boot_id.as_bytes(),
            self.roots_sha256.as_bytes(),
            source,
            self.archive_id.as_bytes(),
            self.maintenance_id.as_bytes(),
            &epoch,
            &revision,
            self.candidate_sha256.as_bytes(),
            self.recovery_sha256.as_bytes(),
            self.exclusion_receipt_sha256.as_bytes(),
            // Pin the structured encoding independently of the JSON wire format.
            b"length-prefixed-be-v1",
        ];
        let mut hash = Sha256::new();
        hash.update(b"chrono.runtime.ledger.binding.v1\0");
        for part in parts {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part);
        }
        format!("{:x}", hash.finalize())
    }
}

impl std::fmt::Debug for LedgerBindingV1 {
    // formal: no decision — Render the established structured identifier as the sole diagnostic field.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerBindingV1")
            .field("binding_sha256", &self.identity_hash())
            .finish()
    }
}

/// Retains the original artifact. Persistence must store these bytes before effects.
/// Parsing/holding this value does not itself persist or authenticate anything.
#[derive(Clone)]
pub struct LedgerBindingArtifactV1 {
    bytes: Vec<u8>,
    bytes_sha256: String,
    binding: LedgerBindingV1,
}

impl LedgerBindingArtifactV1 {
    // formal: blocked — Apply size and schema refusal before invalid accepted binding or changed binding. | ordered validation | Decode and binding equality are unproved.
    pub fn parse_for(
        bytes: &[u8],
        accepted: &LedgerBindingV1,
    ) -> Result<Self, LedgerBindingRefusal> {
        let artifact = Self::parse(bytes)?;
        artifact.binding.validate_for(accepted)?;
        Ok(artifact)
    }

    // formal: blocked — Refuse oversized bytes before decoding and preserve every admitted original byte. | ordered validation | Serde conversion, error precedence and retained bytes are unproved.
    pub fn parse(bytes: &[u8]) -> Result<Self, LedgerBindingRefusal> {
        if !conditions::binding_artifact_size_valid(bytes.len()) {
            return Err(LedgerBindingRefusal::Oversized);
        }
        let binding: LedgerBindingV1 =
            serde_json::from_slice(bytes).map_err(|_| LedgerBindingRefusal::InvalidEvidence)?;
        binding.validate()?;
        Ok(Self {
            bytes: bytes.to_vec(),
            bytes_sha256: format!("{:x}", Sha256::digest(bytes)),
            binding,
        })
    }

    // formal: no decision — Borrow the exact retained artifact field.
    pub fn original_bytes(&self) -> &[u8] {
        &self.bytes
    }

    // formal: no decision — Borrow the exact retained artifact field.
    pub fn bytes_sha256(&self) -> &str {
        &self.bytes_sha256
    }

    // formal: no decision — Borrow the exact retained artifact field.
    pub fn binding(&self) -> &LedgerBindingV1 {
        &self.binding
    }
}

impl std::fmt::Debug for LedgerBindingArtifactV1 {
    // formal: no decision — Render the documented diagnostic fields and redact the rest.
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

use ledger_hex::lower_hex;

// Rule — Accept exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ledger_hex_sha256_rule(value.spec_bytes())))]
pub fn valid_sha256(value: &str) -> bool {
    lower_hex(value, 64)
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
