//! Decide whether the creation of an Agent proves its onboarding message.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored creation of an Agent beside the Agent and the binding of its first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OnboardingProof<'a> {
    pub is_onboarding: bool,
    /// The time in the creation record, and on the Agent.
    pub created_at: (&'a str, &'a str),
    /// The fingerprint in the creation record, and on the Agent.
    pub fingerprint: (&'a str, &'a str),
    pub same_origin: bool,
    pub same_owner: bool,
    /// The recorded creator is the one who sent the command.
    pub same_creator: bool,
}

// Rule — An onboarding message counts only when its Agent was created by the same person, for the same owner, from the same origin, at the same time and with the same request.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures first_binding_onboarding_rule(proof, proved)))]
pub fn onboarding_is_proved(proof: OnboardingProof<'_>) -> bool {
    proof.is_onboarding
        && proof.created_at.0 == proof.created_at.1
        && proof.fingerprint.0 == proof.fingerprint.1
        && proof.same_origin
        && proof.same_owner
        && proof.same_creator
}
