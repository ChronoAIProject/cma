#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_observation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserObservationAction {
    Status,
    Observe,
    Release,
    SetEnabled(bool),
}

// Rule — Explicit enable or disable wins. Otherwise release precedes a named observer, then status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_observation_action_rule(enabled, release, observer, result)))]
pub fn browser_observation_action(
    enabled: Option<bool>,
    release: bool,
    observer: bool,
) -> BrowserObservationAction {
    if let Some(value) = enabled {
        BrowserObservationAction::SetEnabled(value)
    } else if release {
        BrowserObservationAction::Release
    } else if observer {
        BrowserObservationAction::Observe
    } else {
        BrowserObservationAction::Status
    }
}

// Rule — An explicitly supplied observer is 1 to 64 bytes of ASCII letters, digits or hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_observer_spelling_rule(observer@, result)))]
pub fn browser_observer_spelling(observer: &[u8]) -> bool {
    if observer.is_empty() || observer.len() > 64 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= observer.len(),
            forall |i: int| 0 <= i < index ==> browser_observer_byte(#[trigger] observer@[i]),
        decreases observer.len() - index,
    ))]
    while index < observer.len() {
        let byte = observer[index];
        if !matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationReceipt {
    Conflict,
    Validate,
    Accept,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservationIdentity<'a> {
    pub agent: &'a str,
    pub boot: &'a str,
    pub context: Option<&'a str>,
}

// Rule — Verify the addressed Agent and boot before validating the observation. Only a frameless idle reply can differ from the addressed context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_observation_receipt_rule(expected, observed, valid, frame, idle, result)))]
pub fn browser_observation_receipt(
    expected: ObservationIdentity<'_>,
    observed: ObservationIdentity<'_>,
    valid: Option<bool>,
    frame: bool,
    idle: bool,
) -> ObservationReceipt {
    if expected.agent != observed.agent || expected.boot != observed.boot {
        return ObservationReceipt::Conflict;
    }
    match valid {
        None => return ObservationReceipt::Validate,
        Some(false) => return ObservationReceipt::Conflict,
        Some(true) => {}
    }
    let Some(context) = expected.context else {
        return ObservationReceipt::Accept;
    };
    if let Some(observed) = observed.context {
        if observed == context {
            return ObservationReceipt::Accept;
        }
    }
    if !frame && idle {
        ObservationReceipt::Accept
    } else {
        ObservationReceipt::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserEnable {
    CheckPermission,
    Refuse,
    Proceed,
}

// Rule — Only explicit enabling reads the DesktopEnable permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_enable_permission_rule(action, permitted, result)))]
pub fn browser_enable_permission(action: BrowserObservationAction, permitted: Option<bool>) -> BrowserEnable {
    if !matches!(action, BrowserObservationAction::SetEnabled(true)) {
        return BrowserEnable::Proceed;
    }
    match permitted {
        None => BrowserEnable::CheckPermission,
        Some(false) => BrowserEnable::Refuse,
        Some(true) => BrowserEnable::Proceed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserProbe {
    Unsupported,
    Paused,
    Runtime,
}

// Rule — A runtime Browser status read needs both an installed adapter and an active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_feature_probe_rule(adapter, active, result)))]
pub fn browser_feature_probe(adapter: bool, active: bool) -> BrowserProbe {
    if !adapter {
        BrowserProbe::Unsupported
    } else if active {
        BrowserProbe::Runtime
    } else {
        BrowserProbe::Paused
    }
}
