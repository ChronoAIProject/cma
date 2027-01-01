#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_control_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAccess {
    History,
    OperationStatus,
    Mutation,
}

// Rule — Status is a read, but reading a named operation needs the same permission as a mutation.
#[cfg_attr(verus_keep_ghost, verus_spec(access => ensures browser_control_access_rule(status, operation, access)))]
pub fn browser_control_access(status: bool, operation: bool) -> ControlAccess {
    if !status {
        ControlAccess::Mutation
    } else if operation {
        ControlAccess::OperationStatus
    } else {
        ControlAccess::History
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncarnationCheck {
    Missing,
    Conflict,
    Current,
}

// Rule — A missing runtime remains unavailable and a different runtime is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_control_incarnation_rule(actual, expected, result)))]
pub fn browser_control_incarnation(actual: Option<&str>, expected: &str) -> IncarnationCheck {
    match actual {
        None => IncarnationCheck::Missing,
        Some(actual) if actual != expected => IncarnationCheck::Conflict,
        Some(_) => IncarnationCheck::Current,
    }
}

// Rule — A returned operation is established only strictly above the requested revision and within the observed state.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures browser_control_replayed_rule(requested, operation, observed, accepted)))]
pub fn browser_control_replayed(requested: Option<u64>, operation: Option<u64>, observed: u64) -> bool {
    match (requested, operation) {
        (Some(requested), Some(operation)) => requested < operation && operation <= observed,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlFeature {
    Unsupported,
    CheckPermission,
    Forbidden,
    Disabled,
    Observe,
}

// Rule — Report unsupported before checking permission, and report disabled before observing the runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_control_feature_rule(adapter, unsupported, manage, available, result)))]
pub fn browser_control_feature(adapter: bool, unsupported: bool, manage: Option<bool>, available: bool) -> ControlFeature {
    if !adapter || unsupported {
        ControlFeature::Unsupported
    } else {
        match manage {
            None => ControlFeature::CheckPermission,
            Some(false) => ControlFeature::Forbidden,
            Some(true) if available => ControlFeature::Observe,
            Some(true) => ControlFeature::Disabled,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BrowserControlIdentity<'a> {
    pub agent: &'a str,
    pub boot: &'a str,
    pub context: Option<&'a str>,
    pub operation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlReceipt {
    Conflict,
    CheckStatus,
    CheckContext,
    Accept,
}

// Rule — Match the original Agent, boot, addressed context and operation. Check the runtime status before parsing its returned context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_control_receipt_rule(expected, agent, boot, context, operation, status_valid, context_valid, result)))]
pub fn browser_control_receipt(
    expected: BrowserControlIdentity<'_>,
    agent: &str,
    boot: &str,
    context: &str,
    operation: Option<&str>,
    status_valid: Option<bool>,
    context_valid: Option<bool>,
) -> ControlReceipt {
    if expected.agent != agent || expected.boot != boot {
        return ControlReceipt::Conflict;
    }
    if let Some(expected) = expected.context {
        if expected != context {
            return ControlReceipt::Conflict;
        }
    }
    let operation_matches = match (expected.operation, operation) {
        (Some(expected), Some(operation)) => expected == operation,
        (None, None) => true,
        _ => false,
    };
    if !operation_matches {
        return ControlReceipt::Conflict;
    }
    match status_valid {
        None => ControlReceipt::CheckStatus,
        Some(false) => ControlReceipt::Conflict,
        Some(true) => match context_valid {
            None => ControlReceipt::CheckContext,
            Some(false) => ControlReceipt::Conflict,
            Some(true) => ControlReceipt::Accept,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserKeyRead {
    Parse,
    Use,
    Refuse,
}

// Rule — Parse a client key only for managed operation status or mutations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_control_key_rule(access, parsed, result)))]
pub fn browser_control_key(access: ControlAccess, parsed: Option<bool>) -> BrowserKeyRead {
    if matches!(access, ControlAccess::History) {
        return BrowserKeyRead::Use;
    }
    match parsed {
        None => BrowserKeyRead::Parse,
        Some(true) => BrowserKeyRead::Use,
        Some(false) => BrowserKeyRead::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserTakeover {
    ReadPermission,
    RecoverExisting,
    Proceed,
}

// Rule — Status and Return use the existing authority. Other commands need current takeover permission or exact recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_takeover_rule(bypass, permitted, result)))]
pub fn browser_takeover(bypass: bool, permitted: Option<bool>) -> BrowserTakeover {
    if bypass {
        return BrowserTakeover::Proceed;
    }
    match permitted {
        None => BrowserTakeover::ReadPermission,
        Some(false) => BrowserTakeover::RecoverExisting,
        Some(true) => BrowserTakeover::Proceed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserControlObservation {
    Available,
    Unsupported,
    Unknown,
}

// Rule — Only an existing non-unknown observation enables writable control.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_control_observation_rule(known, unsupported, result)))]
pub fn browser_control_observation(known: bool, unsupported: bool) -> BrowserControlObservation {
    if known {
        BrowserControlObservation::Available
    } else if unsupported {
        BrowserControlObservation::Unsupported
    } else {
        BrowserControlObservation::Unknown
    }
}
