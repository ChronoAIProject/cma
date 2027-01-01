//! Identity observed on the receiver of an admitted runtime retirement.

use crate::{
    agent_sandbox::model_pod_binding::PodBinding, provider_finality::RuntimeProviderIncarnation,
};
use cma_runtime_wire::{
    owner_protocol::TransportOwner, runtime::RuntimeHandle, runtime_failure::WireValueError,
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_retirement_spec.rs");

/// A fresh observation that the original allocation name and its owned Pods
/// are absent. Receipt-bound deletion has its own acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAllocationAbsence {
    original: RuntimeProviderIncarnation,
    runtime_version: String,
    pods_version: String,
}

impl RuntimeAllocationAbsence {
    // formal: no decision — Store the original incarnation and the exact two completed observations.
    pub fn new(
        original: RuntimeProviderIncarnation,
        runtime_version: String,
        pods_version: String,
    ) -> Self {
        Self {
            original,
            runtime_version,
            pods_version,
        }
    }

    // formal: no decision — Borrow the original observed runtime incarnation.
    pub fn original(&self) -> &RuntimeProviderIncarnation {
        &self.original
    }

    // formal: no decision — Borrow the original runtime and owned-Pod observation versions in order.
    pub fn observation_versions(&self) -> (&str, &str) {
        (&self.runtime_version, &self.pods_version)
    }
}

/// Provider identity of the receiver, excluding its address and credentials.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetirementPod {
    pub uid: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub container_id: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub restart_count: Option<i32>,
}

impl RetirementPod {
    // formal: no decision — Store the supplied Pod UID without a container incarnation.
    pub fn by_uid(uid: String) -> Self {
        Self {
            uid,
            container_id: None,
            restart_count: None,
        }
    }

    // Rule — Treat the retirement receiver as UID-only exactly when both incarnation fields are absent.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == retirement_pod_uid_only_rule(self),
    ))]
    pub fn is_uid_only(&self) -> bool {
        self.container_id.is_none() && self.restart_count.is_none()
    }
}

impl TryFrom<&PodBinding> for RetirementPod {
    type Error = WireValueError;

    // formal: core — Copy the exact admitted receiver identity and translate each refusal to its existing error. | runtime_retirement::retirement_receiver_identity
    fn try_from(binding: &PodBinding) -> Result<Self, Self::Error> {
        let identity = retirement_receiver_identity(
            &binding.pod_uid,
            binding.runtime_container_id.as_deref(),
            binding.runtime_restart_count,
        )
        .map_err(|fault| match fault {
            RetirementReceiverIdentityFault::MissingContainer => {
                WireValueError::Unavailable("retirement receiver has no container identity".into())
            }
            RetirementReceiverIdentityFault::MissingRestartCount => WireValueError::Unavailable(
                "retirement receiver has no container restart count".into(),
            ),
            RetirementReceiverIdentityFault::InvalidIdentity => {
                WireValueError::Rejected("retirement receiver identity is invalid".into())
            }
        })?;
        Ok(Self {
            uid: identity.pod_uid.to_owned(),
            container_id: Some(identity.container_id.to_owned()),
            restart_count: Some(identity.restart_count),
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RetirementReceiverProbe {
    Reachable(RetirementPod),
    Unreachable(RetirementPod),
    Inconclusive,
}

/// Reconstructs a challenge without retaining an endpoint or secret.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetirementReceiver {
    pub runtime: RuntimeHandle,
    pub pod: RetirementPod,
    pub owner: TransportOwner,
}

/// Negative HTTP observations from an actual retirement challenge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ChallengeRefusal {
    NotFound,
    ServerError,
    Authentication,
    MethodNotAllowed,
}

impl ChallengeRefusal {
    // formal: core — Classify the exact status converted from the caller's HTTP representation. | runtime_retirement::retirement_challenge_refusal
    pub fn from_status(status: impl Into<u16>) -> Option<Self> {
        retirement_challenge_refusal(status.into())
    }
}

// Rule — Classify the exact HTTP status of a retirement challenge.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == retirement_challenge_refusal_rule(status),
))]
pub fn retirement_challenge_refusal(status: u16) -> Option<ChallengeRefusal> {
    match status {
        404 => Some(ChallengeRefusal::NotFound),
        401 | 403 => Some(ChallengeRefusal::Authentication),
        405 => Some(ChallengeRefusal::MethodNotAllowed),
        500..=599 => Some(ChallengeRefusal::ServerError),
        _ => None,
    }
}

// Rule — Allow ordinary retirement failure evidence only for HTTP 404 and 5xx.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == retirement_challenge_unavailable_rule(status),
))]
pub fn retirement_challenge_unavailable(status: u16) -> bool {
    matches!(
        retirement_challenge_refusal(status),
        Some(ChallengeRefusal::NotFound | ChallengeRefusal::ServerError)
    )
}

/// The original Pod UID and the current container incarnation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetirementReceiverIdentity<'a> {
    pub pod_uid: &'a str,
    pub container_id: &'a str,
    pub restart_count: i32,
}

/// Refusals in the order in which the receiver identity is checked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementReceiverIdentityFault {
    MissingContainer,
    MissingRestartCount,
    InvalidIdentity,
}

// Rule — Require both container observations in order and bind the exact Pod UID and incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_receiver_identity_rule(pod_uid, container_id, restart_count, result),
))]
pub fn retirement_receiver_identity<'a>(
    pod_uid: &'a str,
    container_id: Option<&'a str>,
    restart_count: Option<i32>,
) -> Result<RetirementReceiverIdentity<'a>, RetirementReceiverIdentityFault> {
    let Some(container_id) = container_id else {
        return Err(RetirementReceiverIdentityFault::MissingContainer);
    };
    let Some(restart_count) = restart_count else {
        return Err(RetirementReceiverIdentityFault::MissingRestartCount);
    };
    if pod_uid.is_empty() || container_id.is_empty() || restart_count < 0 {
        return Err(RetirementReceiverIdentityFault::InvalidIdentity);
    }
    Ok(RetirementReceiverIdentity {
        pod_uid,
        container_id,
        restart_count,
    })
}
