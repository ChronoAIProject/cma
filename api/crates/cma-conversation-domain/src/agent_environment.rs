//! Availability and identity of the environment that an Agent runs in.

pub use cma_runtime_wire::browser::{BrowserFrame, BrowserObservation, BrowserState};
use cma_types::AgentId;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_environment_spec.rs");

pub struct BrowserSelection {
    pub runtime_incarnation: String,
    pub observer: Option<String>,
    pub context_id: Option<String>,
    pub enabled: Option<bool>,
    pub release: bool,
}

#[derive(Debug, Serialize)]
pub struct BrowserObservationView {
    pub agent_id: String,
    pub runtime_incarnation: String,
    #[serde(flatten)]
    pub observation: BrowserObservation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentAvailability {
    Available,
    Unsupported,
    NotEnabled,
    Forbidden,
    TemporarilyUnavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvironmentFeature {
    pub state: EnvironmentAvailability,
    pub reason: &'static str,
    pub scope: &'static str,
    pub writable: bool,
}

#[derive(Debug, Serialize)]
pub struct AgentEnvironment {
    pub agent_id: String,
    pub policy_revision: u64,
    pub runtime_incarnation: Option<String>,
    pub revalidate_at: Option<String>,
    pub access_revalidate_at: Option<String>,
    pub files: EnvironmentFeature,
    pub operation_output: EnvironmentFeature,
    pub browser: EnvironmentFeature,
    pub replay: EnvironmentFeature,
    pub control: EnvironmentFeature,
}

/// The observed coordinates of the runtime that backs an Agent.
pub trait EnvironmentRuntime {
    fn environment_runtime(&self) -> Option<RuntimeIncarnationFields<'_>>;
}

impl AgentEnvironment {
    // formal: core — Hash the planned identity fields in their stored order. | agent_environment::environment_digest_input
    pub fn incarnation<R: EnvironmentRuntime + ?Sized>(
        agent_id: &AgentId,
        runtime: &R,
    ) -> Option<String> {
        let plan = environment_digest_input(agent_id.as_str(), runtime.environment_runtime())?;
        let mut digest = Sha256::new();
        digest.update(plan.prefix);
        digest.update(plan.agent);
        digest.update(plan.separator);
        digest.update(plan.generation);
        digest.update(plan.boot);
        Some(format!("{:x}", digest.finalize()))
    }
}

impl EnvironmentFeature {
    // formal: core — Publish the decided history feature under its serialized state. | agent_environment::history_feature
    pub fn history(allowed: bool, reason: &'static str) -> Self {
        let decision = history_feature(allowed, reason);
        Self {
            state: match decision.visibility {
                FeatureVisibility::Available => EnvironmentAvailability::Available,
                FeatureVisibility::Forbidden => EnvironmentAvailability::Forbidden,
                FeatureVisibility::Unsupported => EnvironmentAvailability::Unsupported,
            },
            reason: decision.reason,
            scope: decision.scope,
            writable: decision.writable,
        }
    }

    // formal: core — Publish the fixed unsupported feature. | agent_environment::unsupported_feature
    pub fn unsupported() -> Self {
        let decision = unsupported_feature();
        Self {
            state: EnvironmentAvailability::Unsupported,
            reason: decision.reason,
            scope: decision.scope,
            writable: decision.writable,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureVisibility {
    Available,
    Forbidden,
    Unsupported,
}

/// The decided fields of one read-only or unsupported feature.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureDecision {
    pub visibility: FeatureVisibility,
    pub reason: &'static str,
    pub scope: &'static str,
    pub writable: bool,
}

// Rule — History is always read-only. Denial carries the fixed permission reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_feature_rule(allowed, reason, result)))]
pub fn history_feature(allowed: bool, reason: &'static str) -> FeatureDecision {
    let (visibility, reason) = if allowed {
        (FeatureVisibility::Available, reason)
    } else {
        (FeatureVisibility::Forbidden, "view_history_required")
    };
    FeatureDecision {
        visibility,
        reason,
        scope: "agent_turn_history",
        writable: false,
    }
}

// Rule — An unsupported feature is never writable and names no scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unsupported_feature_rule(result)))]
pub fn unsupported_feature() -> FeatureDecision {
    FeatureDecision {
        visibility: FeatureVisibility::Unsupported,
        reason: "not_supported_by_contract",
        scope: "none",
        writable: false,
    }
}

/// The boot identity and provision generation that a runtime reported.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeIncarnationFields<'a> {
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

/// The digest fields of one runtime identity, in the order they are hashed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvironmentDigestInput<'a> {
    pub prefix: &'static [u8],
    pub agent: &'a [u8],
    pub separator: [u8; 1],
    pub generation: [u8; 8],
    pub boot: &'a [u8],
}

// Rule — Identify a runtime only when both its boot identity and generation are known. Frame them with the Agent identity and the generation's most significant byte first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_digest_input_rule(agent, runtime, result)))]
pub fn environment_digest_input<'a>(
    agent: &'a str,
    runtime: Option<RuntimeIncarnationFields<'a>>,
) -> Option<EnvironmentDigestInput<'a>> {
    let fields = runtime?;
    let boot = fields.boot?;
    let value = fields.generation?;
    Some(EnvironmentDigestInput {
        prefix: b"cma-agent-environment-v1\0",
        agent: agent.as_bytes(),
        separator: [0],
        generation: [
            (value / 72_057_594_037_927_936) as u8,
            ((value / 281_474_976_710_656) % 256) as u8,
            ((value / 1_099_511_627_776) % 256) as u8,
            ((value / 4_294_967_296) % 256) as u8,
            ((value / 16_777_216) % 256) as u8,
            ((value / 65_536) % 256) as u8,
            ((value / 256) % 256) as u8,
            (value % 256) as u8,
        ],
        boot: boot.as_bytes(),
    })
}
