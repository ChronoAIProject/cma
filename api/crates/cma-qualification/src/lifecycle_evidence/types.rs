//! Scalar and record types for candidate-bound qualification evidence.

use serde::{Deserialize, Serialize};
use std::fmt::{self, Write};

pub(super) use crate::scalars::safe_positive;
use crate::scalars::{artifact_path, decimal_timestamp, lower_hex, timestamp_value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(pub [u8; 32]);

impl From<Digest> for String {
    fn from(digest: Digest) -> Self {
        let mut encoded = String::with_capacity(64);
        for byte in digest.0 {
            write!(encoded, "{byte:02x}").expect("write to String");
        }
        encoded
    }
}

impl TryFrom<String> for Digest {
    type Error = ScalarError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !lower_hex(value.as_bytes(), 64) {
            return Err(ScalarError);
        }
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let start = index * 2;
            *byte = u8::from_str_radix(&value[start..start + 2], 16).map_err(|_| ScalarError)?;
        }
        Ok(Self(bytes))
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct ScalarError;

impl fmt::Display for ScalarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("qualification evidence scalar is malformed")
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimestampNs(u128);

impl TimestampNs {
    pub fn new(value: u128) -> Result<Self, ScalarError> {
        timestamp_value(value)
            .then_some(Self(value))
            .ok_or(ScalarError)
    }

    pub fn as_nanos(self) -> u128 {
        self.0
    }
}

impl From<TimestampNs> for String {
    fn from(value: TimestampNs) -> Self {
        value.0.to_string()
    }
}

impl TryFrom<String> for TimestampNs {
    type Error = ScalarError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !decimal_timestamp(value.as_bytes()) {
            return Err(ScalarError);
        }
        Self::new(value.parse().map_err(|_| ScalarError)?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lane {
    #[serde(rename = "local-cma-v2")]
    Local,
    Staging,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WitnessScope {
    pub candidate_sha: String,
    pub run_id: String,
    pub manifest_sha256: Digest,
    pub lane: Lane,
    pub row: String,
    pub case_id: String,
    pub sample_id: String,
    pub subject_ref: String,
    pub operation_ref: String,
    pub request_digest: Digest,
    pub resource_digest: Digest,
    pub lineage_digest: Option<Digest>,
    pub effect_digest: Option<Digest>,
}

impl WitnessScope {
    pub(super) fn valid(&self) -> bool {
        lower_hex(self.candidate_sha.as_bytes(), 40)
            && crate::evidence_rules::known_row(&self.row)
            && [
                &self.run_id,
                &self.case_id,
                &self.sample_id,
                &self.subject_ref,
                &self.operation_ref,
            ]
            .into_iter()
            .all(|id| opaque_id(id))
    }
}

pub use crate::evidence_rules::Source;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WitnessContext {
    pub scope: WitnessScope,
    pub source: Source,
    pub source_ref: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub clock_id: String,
    pub utc_unix_ns: TimestampNs,
    pub mono_ns: Option<TimestampNs>,
    pub uncertainty_ns: TimestampNs,
}

impl Stamp {
    pub(super) fn valid(&self) -> bool {
        opaque_id(&self.clock_id)
            && crate::time_rules::valid_stamp(
                self.utc_unix_ns.as_nanos(),
                self.uncertainty_ns.as_nanos(),
            )
    }

    pub(super) fn bounds(&self) -> (u128, u128) {
        let utc = self.utc_unix_ns.as_nanos();
        let uncertainty = self.uncertainty_ns.as_nanos();
        crate::time_rules::bounds(utc, uncertainty)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub path: String,
    pub sha256: Digest,
    pub locator: Option<String>,
}

impl Artifact {
    pub(super) fn valid(&self) -> bool {
        artifact_path(self.path.as_bytes()) && self.locator.as_deref().is_none_or(opaque_id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub owner_digest: Digest,
    pub epoch: u64,
    pub operation_fence: Option<u64>,
    pub runtime_generation: Option<u64>,
}

impl Authority {
    pub(super) fn valid(self) -> bool {
        crate::evidence_rules::authority(
            self.epoch,
            self.operation_fence,
            self.runtime_generation,
        )
    }
}

// formal: blocked — UTF-8 view from str::as_bytes | crate::scalars::identifier
pub(super) fn opaque_id(value: &str) -> bool {
    crate::scalars::identifier(value.as_bytes())
}
