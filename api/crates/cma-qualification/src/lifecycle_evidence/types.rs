//! Scalar and record types for candidate-bound qualification evidence.

use serde::{Deserialize, Serialize};
use std::fmt::{self, Write};

use crate::evidence_rules::{clock_bounds, safe_positive};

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
        if !lower_hex(&value, 64) {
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
        (value < 10_u128.pow(30))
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
        if value.is_empty()
            || value.len() > 30
            || (value.len() > 1 && value.starts_with('0'))
            || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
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
        lower_hex(&self.candidate_sha, 40)
            && matches!(
                self.row.as_str(),
                "8.1-1A"
                    | "8.1-1B"
                    | "8.1-2"
                    | "8.1-3"
                    | "8.1-4"
                    | "8.1-5"
                    | "8.1-6"
                    | "8.1-7"
                    | "8.1-8"
                    | "8.1-9"
                    | "8.2-1"
                    | "8.2-2"
                    | "8.2-3"
                    | "8.2-4"
                    | "8.3-1"
                    | "8.3-2"
                    | "8.3-3"
                    | "8.3-4"
                    | "8.3-5"
            )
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    QualificationHook,
    Operator,
    K8sOperator,
}

impl Source {
    /// The schema names the private qualification observer's capture source runner.
    pub const fn schema_source(self) -> &'static str {
        match self {
            Self::QualificationHook => "runner",
            Self::Operator => "operator",
            Self::K8sOperator => "k8s_operator",
        }
    }
}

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
        opaque_id(&self.clock_id) && self.utc_unix_ns.as_nanos() > self.uncertainty_ns.as_nanos()
    }

    // Both fields are TimestampNs values below 10^30, so their sum fits in u128.
    // formal: core — Compute the saturated observation interval. | evidence_rules::clock_bounds
    pub(super) fn bounds(&self) -> (u128, u128) {
        let utc = self.utc_unix_ns.as_nanos();
        let uncertainty = self.uncertainty_ns.as_nanos();
        clock_bounds(utc, uncertainty)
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
        self.path.len() <= 256
            && self
                .path
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            && self.path.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/')
            })
            && self
                .path
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
            && self.locator.as_deref().is_none_or(opaque_id)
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
        safe_positive(self.epoch)
            && self.operation_fence.is_none_or(safe_positive)
            && self.runtime_generation.is_none_or(safe_positive)
    }
}

pub(super) fn opaque_id(value: &str) -> bool {
    value.len() <= 128
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
