use std::{fmt, time::Duration};

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use uuid::Uuid;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::{
    digest::{write_projection, ByteSink},
    rules, ContractError, RegistryV1, RuntimeSwitchKey, Scope, SwitchValues,
};

const RETIRED_CONTEXT_DEFAULTS: &str =
    "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0";

// Rule — Borrow exactly the stored digest contents.
#[cfg_attr(verus_keep_ghost, verus_spec(view => ensures digest_view_rule(digest, view)))]
#[allow(
    clippy::ptr_arg,
    reason = "Verify the projection from the stored String"
)]
pub fn digest_view(digest: &String) -> &str {
    digest.as_str()
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Revision(i64);

#[cfg(verus_keep_ghost)]
include!("snapshot_spec.rs");

impl Revision {
    pub const ZERO: Self = Self(0);

    // Rule — Preserve the exact nonnegative revision or refuse a negative value.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::proofs::construct_revision(value, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(value: i64) -> Option<Self> {
        if rules::revision_number(value) {
            Some(Self(value))
        } else {
            None
        }
    }

    // formal: no decision — Return the signed revision field unchanged.
    pub fn get(self) -> i64 {
        self.0
    }

    // Rule — Return the exact successor and refuse at the largest signed revision.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::proofs::advance_revision(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn next(self) -> Option<Self> {
        Some(Self(rules::next_revision(self.0)?))
    }
}

impl fmt::Display for Revision {
    // formal: blocked — Forward the original integer and formatter without replacing its flags. | fmt::Display for i64 | Integer formatting depends on the caller’s formatter flags and write dispatch. | revision_limits_and_canonical_decimal
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(out)
    }
}

impl Serialize for Revision {
    // formal: blocked — Pass this revision unchanged to the serializer’s string collection API. | Serde dispatch | The serializer callback is opaque to the typed inventory. | revision_limits_and_canonical_decimal
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Revision {
    // formal: core — Preserve Serde's input error, then parse the exact canonical revision value. | rules::revision_text
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        rules::revision_text(text.as_bytes())
            .map(Self)
            .ok_or_else(|| {
                de::Error::custom(
                    "revision must be a canonical non-negative signed 64-bit decimal string",
                )
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotVersion {
    pub epoch: Uuid,
    pub revision: Revision,
    pub document_schema_version: u16,
    pub registry_version: u16,
    pub defaults_hash: String,
}

impl SnapshotVersion {
    // formal: blocked — Carry the supplied epoch and revision with the fixed V1 fields and cached defaults digest. | OnceLock and sha2 | RegistryV1::defaults_hash uses OnceLock initialization and the SHA-256 library after the checked registry stream. | snapshot_digests_preserve_registry_scope_and_retained_values
    pub fn v1(epoch: Uuid, revision: Revision) -> Self {
        Self {
            epoch,
            revision,
            document_schema_version: 1,
            registry_version: RegistryV1::VERSION,
            defaults_hash: RegistryV1::defaults_hash().to_owned(),
        }
    }

    // formal: core — Require a non-nil epoch and supported document, registry and defaults. | rules::compatible_version
    pub fn validate(&self) -> Result<(), ContractError> {
        let nil = self.epoch.is_nil();
        let schema = self.document_schema_version;
        let registry = self.registry_version;
        // Refuse an unsupported header before initializing the cached registry digest.
        if !rules::compatible_version(nil, schema, registry, true, false)
            || !rules::compatible_version(
                nil,
                schema,
                registry,
                self.defaults_hash == RegistryV1::defaults_hash(),
                self.defaults_hash == RETIRED_CONTEXT_DEFAULTS,
            )
        {
            return Err(ContractError::Incompatible);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Environment,
    Fresh,
    Stale,
    ColdFallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSnapshot {
    version: SnapshotVersion,
    scope: Scope,
    values: SwitchValues,
    digest: String,
}

impl ValidatedSnapshot {
    // formal: blocked — Carry the exact version, scope, digest and catalog entries. | BTreeMap::iter and uuid::Uuid::as_u128 | The opaque map and UUID supply the keyed entries and epoch. | installation_refusals_keep_their_order_and_leave_the_authority_intact
    pub(crate) fn installation_view(&self) -> rules::InstallationSnapshot<'_> {
        let mut values = [None; rules::INSTALLATION_SWITCH_COUNT];
        for (key, value) in self.values.iter() {
            values[key as usize] = Some(value);
        }
        rules::InstallationSnapshot {
            epoch: self.version.epoch.as_u128(),
            revision: self.version.revision.get(),
            document_schema_version: self.version.document_schema_version,
            registry_version: self.version.registry_version,
            defaults_hash: &self.version.defaults_hash,
            scope: self.scope,
            values,
            digest: &self.digest,
        }
    }

    // formal: core — Validate the version before checking scoped membership and hashing the original values. | rules::valid_key_set
    pub fn from_effective(
        version: SnapshotVersion,
        scope: Scope,
        values: SwitchValues,
    ) -> Result<Self, ContractError> {
        version.validate()?;
        values.check_keys(scope, version.defaults_hash == RETIRED_CONTEXT_DEFAULTS)?;
        let mut stream = ByteSink(Vec::new());
        let ordered: Vec<_> = values.iter().collect();
        write_projection(&mut stream, scope, &version.defaults_hash, &ordered);
        Ok(Self {
            version,
            scope,
            values,
            digest: format!("{:x}", Sha256::digest(stream.0)),
        })
    }

    /// A present document may omit overrides for registry defaults.
    // formal: core — Honor explicit overrides and supply the retained retry default only for compatible documents. | rules::retry_override
    pub fn from_overrides(
        version: SnapshotVersion,
        overrides: &SwitchValues,
    ) -> Result<Self, ContractError> {
        let mut values = RegistryV1::defaults(Scope::AgentManager);
        let retry = RuntimeSwitchKey::RetiredContextRetry;
        for (key, value) in overrides.iter() {
            values.insert(key, value);
        }
        if let Some(value) = rules::retry_override(
            version.defaults_hash == RETIRED_CONTEXT_DEFAULTS,
            values.get(retry),
        ) {
            values.insert(retry, value);
        }
        Self::from_effective(version, Scope::AgentManager, values)
    }

    // formal: no decision — Return the stored version field unchanged.
    pub fn version(&self) -> &SnapshotVersion {
        &self.version
    }

    // formal: no decision — Return the stored scope field unchanged.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    // formal: no decision — Return the stored values field unchanged.
    pub fn values(&self) -> &SwitchValues {
        &self.values
    }

    // formal: core — Borrow the stored digest through the checked string view. | snapshot::digest_view
    pub fn digest(&self) -> &str {
        digest_view(&self.digest)
    }

    // formal: core — Filter for the gateway and round the authority age up to bounded wire milliseconds. | rules::projection_millis
    pub(crate) fn project(&self, age: Duration, stale: bool) -> Result<Projection, ContractError> {
        let projected = Self::from_effective(
            self.version.clone(),
            Scope::EventGateway,
            self.values
                .iter()
                .filter(|(key, _)| Scope::EventGateway.includes(*key))
                .collect(),
        )?;
        Ok(Projection {
            version: projected.version,
            scope: projected.scope,
            values: projected.values,
            digest: projected.digest,
            source_age_ms: rules::projection_millis(age.as_nanos()),
            stale,
        })
    }
}

/// The complete Event Gateway projection. The age includes time already
/// elapsed at the authority and must travel with the values.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Projection {
    pub version: SnapshotVersion,
    pub scope: Scope,
    pub values: SwitchValues,
    pub digest: String,
    pub source_age_ms: u64,
    pub stale: bool,
}

impl Projection {
    // formal: core — Refuse non-gateway projections before checking version, key set and digest. | rules::projection_scope
    pub(crate) fn into_snapshot(self) -> Result<ValidatedSnapshot, ContractError> {
        if !rules::projection_scope(self.scope as isize) {
            return Err(ContractError::InvalidScope);
        }
        let snapshot = ValidatedSnapshot::from_effective(self.version, self.scope, self.values)?;
        if !rules::matching_digest(&self.digest, &snapshot.digest) {
            return Err(ContractError::DigestMismatch);
        }
        Ok(snapshot)
    }
}
