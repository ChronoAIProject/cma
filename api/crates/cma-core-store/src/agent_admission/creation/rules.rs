//! Decide which gates a new Agent must pass, and where its first command comes from.
use crate::agent_admission::first_command::rules::AdmissionPath;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A claim came with a request that no lifecycle operation sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForeignClaim;

// Rule — A claim is sealed for exactly the lifecycle operation that sent the request. A request without a claim seals none, and a claim with any other request is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures agent_creation_claim_rule(token, operation, claim)))]
pub fn lifecycle_claim<'a>(
    token: Option<&'a str>,
    operation: Option<&'a str>,
) -> Result<Option<(&'a str, &'a str)>, ForeignClaim> {
    match (token, operation) {
        (None, _) => Ok(None),
        (Some(token), Some(operation)) => Ok(Some((operation, token))),
        (Some(_), None) => Err(ForeignClaim),
    }
}

/// Whether the owner of the Sandbox is judged for a new Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionCredit<P> {
    /// Judge the owner, with the standing that was read before, if there is one.
    Check(Option<P>),
    /// The roster that the admitted creation of its Sandbox has pinned. That creation was judged already.
    PinnedCreate,
}

// Rule — Only an Agent of a pinned roster is admitted without judging the owner. Every other one is judged, also without a standing that was read before.
#[cfg_attr(verus_keep_ghost, verus_spec(judged => ensures agent_creation_credit_rule(credit, judged)))]
pub fn judged_credit<P>(credit: AdmissionCredit<P>) -> Option<Option<P>> {
    match credit {
        AdmissionCredit::Check(preflight) => Some(preflight),
        AdmissionCredit::PinnedCreate => None,
    }
}

// Rule — A gate that was asked must have answered yes. A gate that this request does not need stops nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures agent_creation_gate_rule(answer, holds)))]
pub fn gate_holds(answer: Option<bool>) -> bool {
    match answer {
        Some(answer) => answer,
        None => true,
    }
}

// Rule — A new Agent does not keep a first message that lives on only as a command.
#[cfg_attr(verus_keep_ghost, verus_spec(keeps => ensures agent_creation_message_rule(path, keeps)))]
pub fn keeps_message(path: AdmissionPath) -> bool {
    !matches!(path, AdmissionPath::NonLifecycle)
}

/// Where the first command of a new Agent comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandOrigin {
    /// The Agent has no first message, so it has no first command.
    Nothing,
    /// The binding of the first message names it.
    Named,
    /// It is reserved for the message now.
    Reserved,
    /// The onboarding message was not bound to a command.
    Unattached,
    /// The message of a Trigger was not bound to a command.
    Conflict,
}

// Rule — A Trigger and the onboarding take the command that their message names, and are refused without one. Every other first message reserves its command now.
#[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures agent_creation_command_rule(path, named, origin)))]
pub fn command_origin(path: AdmissionPath, named: bool) -> CommandOrigin {
    match path {
        AdmissionPath::NoFirstMessage => CommandOrigin::Nothing,
        AdmissionPath::NonLifecycle => CommandOrigin::Reserved,
        AdmissionPath::Onboarding => {
            if named {
                CommandOrigin::Named
            } else {
                CommandOrigin::Unattached
            }
        }
        AdmissionPath::Trigger => {
            if named {
                CommandOrigin::Named
            } else {
                CommandOrigin::Conflict
            }
        }
    }
}
