use std::{fmt, time::Duration};

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{ContractError, RegistryV1, RuntimeSwitchKey, Scope, SwitchValues};

const RETIRED_CONTEXT_DEFAULTS: &str =
    "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0";

#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub struct Revision(i64);

impl Revision {
    pub const ZERO: Self = Self(0);

    pub fn new(value: i64) -> Option<Self> {
        (value >= 0).then_some(Self(value))
    }

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(out)
    }
}

impl Serialize for Revision {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Revision {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let invalid = || {
            de::Error::custom(
                "revision must be a canonical non-negative signed 64-bit decimal string",
            )
        };
        if text.is_empty()
            || text.len() > 19
            || !text.bytes().all(|b| b.is_ascii_digit())
            || (text.len() > 1 && text.starts_with('0'))
        {
            return Err(invalid());
        }
        text.parse::<i64>()
            .ok()
            .and_then(Self::new)
            .ok_or_else(invalid)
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
    pub fn v1(epoch: Uuid, revision: Revision) -> Self {
        Self {
            epoch,
            revision,
            document_schema_version: 1,
            registry_version: RegistryV1::VERSION,
            defaults_hash: RegistryV1::defaults_hash().to_owned(),
        }
    }

    pub fn validate(&self) -> Result<(), ContractError> {
        if self.epoch.is_nil()
            || self.document_schema_version != 1
            || self.registry_version != RegistryV1::VERSION
            || (self.defaults_hash != RegistryV1::defaults_hash()
                && self.defaults_hash != RETIRED_CONTEXT_DEFAULTS)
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
    pub fn from_effective(
        version: SnapshotVersion,
        scope: Scope,
        values: SwitchValues,
    ) -> Result<Self, ContractError> {
        version.validate()?;
        if version.defaults_hash == RETIRED_CONTEXT_DEFAULTS {
            if values.get(RuntimeSwitchKey::RetiredContextRetry).is_none() {
                return Err(ContractError::InvalidScope);
            }
            let mut active = values.clone();
            active.remove(RuntimeSwitchKey::RetiredContextRetry);
            active.require_complete(scope)?;
        } else {
            values.require_complete(scope)?;
        }
        let mut hash = Sha256::new();
        hash.update(b"cma-runtime-switch-projection-v1\n");
        hash.update(scope.wire_name().as_bytes());
        hash.update(version.defaults_hash.as_bytes());
        for (key, value) in values.iter() {
            hash.update(key.spec().name.as_bytes());
            hash.update([u8::from(value)]);
        }
        Ok(Self {
            version,
            scope,
            values,
            digest: format!("{:x}", hash.finalize()),
        })
    }

    /// A present document may omit overrides for registry defaults.
    pub fn from_overrides(
        version: SnapshotVersion,
        overrides: &SwitchValues,
    ) -> Result<Self, ContractError> {
        let mut values = RegistryV1::defaults(Scope::AgentManager);
        if version.defaults_hash == RETIRED_CONTEXT_DEFAULTS {
            values.insert(RuntimeSwitchKey::RetiredContextRetry, false);
        }
        for (key, value) in overrides.iter() {
            values.insert(key, value);
        }
        Self::from_effective(version, Scope::AgentManager, values)
    }

    pub fn version(&self) -> &SnapshotVersion {
        &self.version
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn values(&self) -> &SwitchValues {
        &self.values
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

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
            source_age_ms: age
                .as_millis()
                .saturating_add(u128::from(!age.subsec_nanos().is_multiple_of(1_000_000)))
                .try_into()
                .unwrap_or(u64::MAX),
            stale,
        })
    }
}

/// The complete Event Gateway projection. The age includes time already
/// elapsed at the authority and must travel with the values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub version: SnapshotVersion,
    pub scope: Scope,
    pub values: SwitchValues,
    pub digest: String,
    pub source_age_ms: u64,
    pub stale: bool,
}

impl Projection {
    pub(crate) fn into_snapshot(self) -> Result<ValidatedSnapshot, ContractError> {
        if self.scope != Scope::EventGateway {
            return Err(ContractError::InvalidScope);
        }
        let snapshot = ValidatedSnapshot::from_effective(self.version, self.scope, self.values)?;
        if snapshot.digest != self.digest {
            return Err(ContractError::DigestMismatch);
        }
        Ok(snapshot)
    }
}
