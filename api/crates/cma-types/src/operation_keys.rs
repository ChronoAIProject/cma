//! Stable keys and shard assignments for durable operations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operation_keys_spec.rs");
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ids::WorkspaceId;

/// The number of durable shard buckets, independent of the worker count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SHARD_BUCKET_COUNT: u16 = 1024;

/// Assign a sandbox to a durable bucket using IEEE CRC-32 of its UTF-8 bytes.
// formal: core — Pass the complete sandbox ID to the shared shard function. | operation_keys::selection::bucket
pub fn sandbox_shard_id(sandbox_id: &str) -> u16 {
    crc32_shard_id(sandbox_id)
}

/// Assign a warm pool or release lane to a durable bucket using IEEE CRC-32 of its UTF-8 bytes.
// formal: core — Pass the complete pool or release lane ID to the shared shard function. | operation_keys::selection::bucket
pub fn pool_shard_id(pool_id: &str) -> u16 {
    crc32_shard_id(pool_id)
}

mod key_inputs;
mod selection;

// formal: core — Reduce the IEEE CRC-32 of the UTF-8 bytes to one of 1024 buckets. | operation_keys::selection::bucket
fn crc32_shard_id(id: &str) -> u16 {
    selection::bucket(crc32fast::hash(id.as_bytes()))
}

/// The persisted identity from which operation retries derive their keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeterministicKeyTree {
    resource_id: String,
    op_id: String,
    op_fence: u64,
}

impl DeterministicKeyTree {
    // formal: no decision — Keep resource ID, operation ID and fence for retries.
    pub fn new(resource_id: impl Into<String>, op_id: impl Into<String>, op_fence: u64) -> Self {
        Self {
            resource_id: resource_id.into(),
            op_id: op_id.into(),
            op_fence,
        }
    }

    /// Scope a client key to its owner and route.
    ///
    /// Colon-free owners and routes retain the v2 ingress digest. A colon in
    /// either component uses a distinct prefix and length framing to preserve
    /// field boundaries. The client key may contain colons in both forms.
    // formal: core — Use length framing if owner or route contains a colon. Otherwise preserve the legacy ingress digest. | operation_keys::selection::ingress
    pub fn ingress_scope_key(owner_id: &str, route: &str, client_key: &str) -> String {
        match selection::ingress(owner_id.as_bytes(), route.as_bytes()) {
            selection::Encoding::Framed => {
                framed_sha256_hex(b"cma:v2:ing-framed:", &[owner_id, route, client_key])
            }
            selection::Encoding::Legacy => {
                sha256_hex(format!("cma:v2:ing:{owner_id}:{route}:{client_key}").as_bytes())
            }
        }
    }

    /// Tie issuance and its compensation to the same operation generation.
    // formal: core — Select the credential target and mint action for this operation generation. | operation_keys::key_inputs::effect_inputs
    pub fn credential_issuance_key(&self) -> DerivedOpKey {
        self.effect_key(key_inputs::Effect::Credential)
    }

    /// Name the allocation by sandbox so successive operations find it.
    // formal: no decision — Prefix the sandbox ID with sbx- to name the allocation.
    pub fn runtime_allocation_name(sandbox_id: &str) -> String {
        format!("sbx-{sandbox_id}")
    }

    /// Scope a supervisor action to the operation generation that admitted it.
    // formal: core — Select the supervisor target and retain the supplied action for this operation generation. | operation_keys::key_inputs::effect_inputs
    pub fn supervisor_operation_key(&self, action: &str) -> DerivedOpKey {
        self.effect_key(key_inputs::Effect::Supervisor(action))
    }

    /// Identify a newly admitted profile Workspace within the receiver's ID limit.
    // formal: core — Use the default name for profile zero and a numbered name otherwise. Prefix 60 digest characters with wks_. | operation_keys::selection::workspace
    pub fn bootstrap_workspace_id(&self, profile_index: u16) -> WorkspaceId {
        let key = match selection::workspace(profile_index) {
            selection::Action::Default => self.supervisor_operation_key("default-workspace"),
            selection::Action::Profile(index) => {
                self.supervisor_operation_key(&format!("profile-workspace-{index}"))
            }
        };
        WorkspaceId(format!(
            "wks_{}",
            hex_prefix(key.as_str(), selection::Name::Workspace)
        ))
    }

    /// Identify funding for an admitted runtime generation. The adapter keeps
    /// any already persisted external operation identifier when replaying it.
    // formal: core — Key a funding operation by resource, operation, fence and runtime generation. | operation_keys::key_inputs::funding_inputs
    pub fn funding_operation_key(&self, runtime_generation: u64) -> DerivedOpKey {
        DerivedOpKey::from_parts(&key_inputs::funding_inputs(
            &self.resource_id,
            &self.op_id,
            &self.op_fence.to_string(),
            &runtime_generation.to_string(),
        ))
    }

    /// Identify one reservation window within that funding operation. Persist
    /// the slot before dispatch and reuse the resulting identity on release.
    // formal: core — Key a reservation by the funding operation key and the persisted window slot. | operation_keys::key_inputs::reservation_inputs
    pub fn funding_reservation_key(
        &self,
        runtime_generation: u64,
        window_slot: u64,
    ) -> DerivedOpKey {
        let operation = self.funding_operation_key(runtime_generation);
        DerivedOpKey::from_parts(&key_inputs::reservation_inputs(
            operation.as_str(),
            &window_slot.to_string(),
        ))
    }

    /// Identify a provider mutation by its immutable target and persisted
    /// dispatch sequence. Retrying the same dispatch reuses the sequence.
    // formal: core — Key a provider dispatch by operation identity, action, target and dispatch sequence. | operation_keys::key_inputs::provider_inputs
    pub fn provider_mutation_key(
        &self,
        action: &str,
        target: &str,
        dispatch_sequence: u64,
    ) -> DerivedOpKey {
        DerivedOpKey::from_parts(&key_inputs::provider_inputs(
            &self.resource_id,
            &self.op_id,
            &self.op_fence.to_string(),
            action,
            target,
            &dispatch_sequence.to_string(),
        ))
    }

    /// Bind one provisioning pool-selection attempt to its unique claim lease key.
    // formal: core — Select the warm pool target and claim lease action for this provisioning attempt. | operation_keys::key_inputs::effect_inputs
    pub fn pool_claim_lease_key(&self) -> DerivedOpKey {
        self.effect_key(key_inputs::Effect::PoolClaim)
    }

    /// Derive a deterministic 48-hex pool claim identity for an allocation attempt.
    ///
    /// Length-framed SHA-256 preserves field boundaries across retries and replica
    /// takeovers without random identifiers. Lower layers attach any transport prefix.
    // formal: core — Take 48 hex digits of the framed deployment, sandbox and generation digest. | operation_keys::selection::prefix
    pub fn pool_claim_name(deployment: &str, sandbox_id: &str, generation: u64) -> String {
        let generation = generation.to_string();
        let digest = framed_sha256_hex(
            b"cma:v2:pool-claim:",
            &[deployment, sandbox_id, &generation],
        );
        hex_prefix(&digest, selection::Name::PoolClaim).to_owned()
    }

    /// Deduplicate each kind of compensation for a resource generation.
    // formal: core — Key debt by resource, debt kind and operation fence. | operation_keys::key_inputs::debt_input
    pub fn compensation_debt_key(&self, kind: CompensationDebtKind) -> String {
        let input =
            key_inputs::debt_input(&self.resource_id, kind.as_str(), &self.op_fence.to_string());
        sha256_hex(input.as_bytes())
    }

    /// Derive an external compensation key from the admitted operation and an
    /// immutable target identity. Claim renewal and takeover leave it unchanged.
    // formal: core — Key a compensation effect by operation identity, debt kind, action and target. | operation_keys::key_inputs::compensation_inputs
    pub fn compensation_effect_key(
        &self,
        kind: CompensationDebtKind,
        action: &str,
        target: &str,
    ) -> DerivedOpKey {
        DerivedOpKey::from_parts(&key_inputs::compensation_inputs(
            &self.resource_id,
            &self.op_id,
            &self.op_fence.to_string(),
            kind.as_str(),
            action,
            target,
        ))
    }

    // formal: core — Frame resource ID, operation ID, fence, target and action in that order. | operation_keys::key_inputs::effect_inputs
    fn effect_key(&self, kind: key_inputs::Effect<'_>) -> DerivedOpKey {
        DerivedOpKey::from_parts(&key_inputs::effect_inputs(
            &self.resource_id,
            &self.op_id,
            &self.op_fence.to_string(),
            kind,
        ))
    }
}

/// A lowercase SHA-256 key derived from an admitted operation's identity.
///
/// ```compile_fail,E0423
/// use cma_types::operation_keys::DerivedOpKey;
/// let _ = DerivedOpKey(String::from("arbitrary"));
/// ```
///
/// ```compile_fail,E0624
/// use cma_types::operation_keys::DerivedOpKey;
/// let _ = DerivedOpKey::from_parts(&["arbitrary"]);
/// ```
///
/// ```compile_fail,E0277
/// use cma_types::operation_keys::DerivedOpKey;
/// let _: DerivedOpKey = Default::default();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DerivedOpKey(String);

impl DerivedOpKey {
    // formal: core — Frame the supplied parts under the operation prefix and retain the full digest. | operation_keys::selection::frame
    fn from_parts<const N: usize>(parts: &[&str; N]) -> Self {
        Self(framed_sha256_hex(b"cma:v2:op:", parts))
    }

    // Projection — Borrow the complete stored operation key.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stored_key(key_value(self), r)))]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DerivedOpKey {
    // formal: no decision — Display the complete key unchanged.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A side effect that can be compensated independently.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum CompensationDebtKind {
    CredentialRevoke,
    ChannelUnbind,
    HomeStorageRelease,
    PoolClaimCleanup,
}

impl CompensationDebtKind {
    /// Stable value used in debt keys, stored records and metric labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures debt_label(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CredentialRevoke => "credential_revoke",
            Self::ChannelUnbind => "channel_unbind",
            Self::HomeStorageRelease => "home_storage_release",
            Self::PoolClaimCleanup => "pool_claim_cleanup",
        }
    }
}

/// The lifecycle of a durable compensation record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum OutboxStatus {
    /// Protects a prospective effect until commit clears it or rollback activates it.
    GuardPending,
    Pending,
    Settled,
    DeadLetter,
}

impl OutboxStatus {
    /// Stable value used in stored records and metric labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures outbox_label(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GuardPending => "guard_pending",
            Self::Pending => "pending",
            Self::Settled => "settled",
            Self::DeadLetter => "dead_letter",
        }
    }
}

/// Hash a validated, canonical payload for the ingress replay comparison.
///
/// The caller supplies the canonical bytes for its payload format so equivalent
/// requests produce the same digest across retries.
// formal: no decision — Hash the caller-supplied canonical payload bytes for replay comparison.
pub fn ingress_payload_digest(canonical_payload: &[u8]) -> String {
    sha256_hex(canonical_payload)
}

// formal: no decision — Render the entire digest in lowercase hexadecimal.
fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// formal: core — Borrow 60 bytes for a workspace or 48 for a pool claim from a 64-byte ASCII digest. | operation_keys::selection::prefix
fn hex_prefix(digest: &str, name: selection::Name) -> &str {
    let hex = digest.as_bytes().try_into().expect("64 SHA-256 hex digits");
    std::str::from_utf8(selection::prefix(hex, name)).expect("ASCII hex")
}

// formal: core — Hash the prefix followed by each big-endian 64-bit byte length and UTF-8 field. | operation_keys::selection::frame
fn framed_sha256_hex<const N: usize>(prefix: &[u8], parts: &[&str; N]) -> String {
    let mut digest = Sha256::new();
    digest.update(prefix);
    let fields = parts.map(str::as_bytes);
    let mut i = 0;
    while let Some((length, bytes)) = selection::frame(&fields, i) {
        digest.update(length);
        digest.update(bytes);
        i += 1;
    }
    format!("{:x}", digest.finalize())
}

#[cfg(test)]
#[path = "operation_keys_tests.rs"]
mod tests;
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CompensationDebtKind { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CompensationDebtKind { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OutboxStatus { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OutboxStatus { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
