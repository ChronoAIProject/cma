use std::{collections::BTreeMap, fmt, time::Duration};

use serde::{
    de::{self, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Environment, Revision, Scope};

use super::{registry::environment_name, AcceptanceDecision, AcceptanceKey, AcceptanceRegistry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("unsupported acceptance projection version")]
    Incompatible,
    #[error("acceptance projection does not match its authority binding")]
    Binding,
    #[error("acceptance projection has the wrong defaults digest")]
    Defaults,
    #[error("acceptance projection has an invalid key set")]
    KeySet,
    #[error("duplicate acceptance switch")]
    DuplicateKey,
    #[error("acceptance projection contains an inconsistent decision")]
    Decision,
    #[error("acceptance projection digest does not match its contents")]
    Digest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcceptanceProfile {
    #[serde(rename = "acceptance-v2")]
    V2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptanceBinding {
    pub environment: Environment,
    pub profile: AcceptanceProfile,
    pub scope: Scope,
    pub epoch: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceVersion {
    pub epoch: Uuid,
    pub revision: Revision,
    pub document_schema_version: u16,
    pub registry_version: u16,
    pub defaults_digest: String,
}

impl AcceptanceVersion {
    pub const SCHEMA_VERSION: u16 = 2;

    fn for_binding(
        binding: AcceptanceBinding,
        revision: Revision,
    ) -> Result<Self, ValidationError> {
        let defaults_digest = AcceptanceRegistry::defaults_digest(binding.environment)
            .ok_or(ValidationError::Binding)?;
        if binding.epoch.is_nil() {
            return Err(ValidationError::Binding);
        }
        Ok(Self {
            epoch: binding.epoch,
            revision,
            document_schema_version: Self::SCHEMA_VERSION,
            registry_version: AcceptanceRegistry::VERSION,
            defaults_digest,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AcceptanceDecisions(BTreeMap<AcceptanceKey, AcceptanceDecision>);

impl AcceptanceDecisions {
    pub fn try_from_entries(
        entries: impl IntoIterator<Item = (AcceptanceKey, AcceptanceDecision)>,
    ) -> Result<Self, ValidationError> {
        let mut decisions = BTreeMap::new();
        for (key, decision) in entries {
            if decisions.insert(key, decision).is_some() {
                return Err(ValidationError::DuplicateKey);
            }
        }
        Ok(Self(decisions))
    }

    pub fn get(&self, key: AcceptanceKey) -> Option<AcceptanceDecision> {
        self.0.get(&key).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (AcceptanceKey, AcceptanceDecision)> + '_ {
        self.0.iter().map(|(&key, &decision)| (key, decision))
    }
}

impl<'de> Deserialize<'de> for AcceptanceDecisions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct DecisionsVisitor;
        impl<'de> Visitor<'de> for DecisionsVisitor {
            type Value = AcceptanceDecisions;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of distinct acceptance switch decisions")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
                let mut decisions = BTreeMap::new();
                while let Some((key, decision)) = input.next_entry()? {
                    if decisions.insert(key, decision).is_some() {
                        return Err(de::Error::custom(ValidationError::DuplicateKey));
                    }
                }
                Ok(AcceptanceDecisions(decisions))
            }
        }
        deserializer.deserialize_map(DecisionsVisitor)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Environment", rename_all = "snake_case")]
enum WireEnvironment {
    Development,
    Staging,
    Production,
    Unknown,
}

/// Wire data from the versioned authority. Validate it against the expected
/// binding from the authenticated transport before handing it to a reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceProjection {
    pub version: AcceptanceVersion,
    #[serde(with = "WireEnvironment")]
    pub environment: Environment,
    pub profile: AcceptanceProfile,
    pub scope: Scope,
    pub decisions: AcceptanceDecisions,
    pub digest: String,
    pub source_age_ms: u64,
    pub stale: bool,
}

impl AcceptanceProjection {
    pub fn from_authority(
        binding: AcceptanceBinding,
        revision: Revision,
        decisions: AcceptanceDecisions,
        source_age_ms: u64,
        stale: bool,
    ) -> Result<Self, ValidationError> {
        let version = AcceptanceVersion::for_binding(binding, revision)?;
        let mut projection = Self {
            version,
            environment: binding.environment,
            profile: binding.profile,
            scope: binding.scope,
            decisions,
            digest: String::new(),
            source_age_ms,
            stale,
        };
        projection.validate_decisions()?;
        projection.digest = projection.contents_digest()?;
        Ok(projection)
    }

    pub fn validate(
        self,
        binding: AcceptanceBinding,
    ) -> Result<ValidatedAcceptanceSnapshot, ValidationError> {
        if self.version.document_schema_version != AcceptanceVersion::SCHEMA_VERSION
            || self.version.registry_version != AcceptanceRegistry::VERSION
        {
            return Err(ValidationError::Incompatible);
        }
        if self.binding() != binding {
            return Err(ValidationError::Binding);
        }
        let expected = AcceptanceVersion::for_binding(binding, self.version.revision)?;
        if self.version.defaults_digest != expected.defaults_digest {
            return Err(ValidationError::Defaults);
        }
        self.validate_decisions()?;
        if self.digest != self.contents_digest()? {
            return Err(ValidationError::Digest);
        }
        Ok(ValidatedAcceptanceSnapshot(self))
    }

    fn binding(&self) -> AcceptanceBinding {
        AcceptanceBinding {
            environment: self.environment,
            profile: self.profile,
            scope: self.scope,
            epoch: self.version.epoch,
        }
    }

    fn validate_decisions(&self) -> Result<(), ValidationError> {
        if !self
            .decisions
            .0
            .keys()
            .copied()
            .eq(AcceptanceRegistry::keys(self.scope))
        {
            return Err(ValidationError::KeySet);
        }
        if self.decisions.iter().any(|(key, decision)| {
            !decision.valid_for(key, self.environment, self.version.revision)
        }) {
            return Err(ValidationError::Decision);
        }
        Ok(())
    }

    fn contents_digest(&self) -> Result<String, ValidationError> {
        let environment = environment_name(self.environment).ok_or(ValidationError::Binding)?;
        let mut hash = Sha256::new();
        hash.update(b"cma-runtime-switch-projection-v2\n");
        hash.update(format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            AcceptanceRegistry::PROFILE_ID,
            environment,
            self.scope.wire_name(),
            self.version.epoch,
            self.version.revision,
            self.version.document_schema_version,
            self.version.registry_version,
            self.version.defaults_digest
        ));
        // Source age and staleness change as the same immutable revision is served.
        for (key, decision) in self.decisions.iter() {
            let enabled = match decision.enabled {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            };
            let change_revision = decision.change_revision.map_or(-1, Revision::get);
            hash.update(format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                key.spec().name,
                enabled,
                decision.source as u8,
                decision.readiness as u8,
                decision.reason as u8,
                change_revision,
            ));
        }
        Ok(format!("{:x}", hash.finalize()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedAcceptanceSnapshot(AcceptanceProjection);

impl ValidatedAcceptanceSnapshot {
    pub fn binding(&self) -> AcceptanceBinding {
        self.0.binding()
    }

    pub fn version(&self) -> &AcceptanceVersion {
        &self.0.version
    }

    pub fn decisions(&self) -> &AcceptanceDecisions {
        &self.0.decisions
    }

    pub fn digest(&self) -> &str {
        &self.0.digest
    }

    pub fn source_age(&self) -> Duration {
        Duration::from_millis(self.0.source_age_ms)
    }

    pub fn is_stale(&self) -> bool {
        self.0.stale
    }
}
