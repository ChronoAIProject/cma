//! Exact identity fields returned by the retained effect provider.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("effect_intent_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EffectReceiver<'a> {
    pub kind: u8,
    pub instance: &'a str,
    pub incarnation: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EffectExecution<'a> {
    pub command: &'a str,
    pub fingerprint: &'a str,
    pub dispatch: u64,
    pub prompt: &'a str,
    pub turn: &'a str,
    pub agent: &'a str,
    pub receiver: EffectReceiver<'a>,
    pub attempt: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EffectShare<'a> {
    pub origin: &'a str,
    pub share: &'a str,
    pub generation: u64,
    pub share_revision: u64,
    pub target: &'a str,
    pub capability: u8,
    pub policy_revision: u64,
    pub actor: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EffectAuthority<'a> {
    pub owner: &'a str,
    pub actor: &'a str,
    pub target: &'a str,
    pub capability: u8,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum EffectGrant<'a> {
    Share(EffectShare<'a>),
    Owner(EffectAuthority<'a>),
    Operator(EffectAuthority<'a>),
    Organization { authority: EffectAuthority<'a>, issuer: &'a str, organization: &'a str, role: &'a str },
    Binding { authority: EffectAuthority<'a>, binding: &'a str, generation: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EffectIntent<'a> {
    pub id: &'a str,
    pub execution: EffectExecution<'a>,
    pub registration: &'a str,
    pub grant: EffectGrant<'a>,
    pub operation: u8,
    pub request: &'a str,
    pub provider_idempotency: Option<&'a str>,
}

// Rule — Provider evidence must name the same request, execution, registration and original authorization, field for field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_effect_intent_rule(expected, observed, result)))]
pub fn same_effect_intent(expected: EffectIntent<'_>, observed: EffectIntent<'_>) -> bool {
    if expected.id != observed.id
        || expected.registration != observed.registration
        || expected.operation != observed.operation
        || expected.request != observed.request
    {
        return false;
    }
    let left = expected.execution;
    let right = observed.execution;
    if left.command != right.command
        || left.fingerprint != right.fingerprint
        || left.dispatch != right.dispatch
        || left.prompt != right.prompt
        || left.turn != right.turn
        || left.agent != right.agent
        || left.attempt != right.attempt
        || left.receiver.kind != right.receiver.kind
        || left.receiver.instance != right.receiver.instance
        || left.receiver.incarnation != right.receiver.incarnation
        || left.receiver.boot != right.receiver.boot
    {
        return false;
    }
    if !match (expected.provider_idempotency, observed.provider_idempotency) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    } {
        return false;
    }

    let (left, right) = match (expected.grant, observed.grant) {
        (EffectGrant::Share(left), EffectGrant::Share(right)) => {
            return left.origin == right.origin
                && left.share == right.share
                && left.generation == right.generation
                && left.share_revision == right.share_revision
                && left.target == right.target
                && left.capability == right.capability
                && left.policy_revision == right.policy_revision
                && left.actor == right.actor;
        }
        (EffectGrant::Owner(left), EffectGrant::Owner(right))
        | (EffectGrant::Operator(left), EffectGrant::Operator(right)) => (left, right),
        (EffectGrant::Organization { authority: left, issuer, organization, role },
         EffectGrant::Organization { authority: right, issuer: next_issuer, organization: next_organization, role: next_role })
            if issuer == next_issuer && organization == next_organization && role == next_role => (left, right),
        (EffectGrant::Binding { authority: left, binding, generation },
         EffectGrant::Binding { authority: right, binding: next_binding, generation: next_generation })
            if binding == next_binding && generation == next_generation => (left, right),
        _ => return false,
    };
    left.owner == right.owner
        && left.actor == right.actor
        && left.target == right.target
        && left.capability == right.capability
}
