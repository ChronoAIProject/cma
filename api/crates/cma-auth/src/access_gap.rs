//! Decisions before a credential reservation and after a personal permission change.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_gap_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStep {
    Existing,
    Renew,
    Wait,
}

// Rule — Only an offered exchange allows a wait for missing access or one renewal after a definite unauthorized response.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures key_step_rule(enabled, status, renewed, result)
))]
pub fn key_step(enabled: bool, status: Option<u16>, renewed: bool) -> KeyStep {
    match status {
        None if enabled => KeyStep::Wait,
        Some(401) if enabled && !renewed => KeyStep::Renew,
        Some(401) if enabled => KeyStep::Wait,
        _ => KeyStep::Existing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressStep {
    Refuse,
    Unavailable,
    Renew,
    Fetch,
    Wake,
}

// Rule — Only a signed person with a session can refresh access. Renew once before fetching a replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures press_step_rule(person, session, enabled, working, renewable, attempted, result)
))]
pub fn press_step(
    person: bool,
    session: bool,
    enabled: bool,
    working: bool,
    renewable: bool,
    attempted: bool,
) -> PressStep {
    if !person || !session {
        PressStep::Refuse
    } else if !enabled {
        PressStep::Unavailable
    } else if renewable && !attempted {
        PressStep::Renew
    } else if working {
        PressStep::Wake
    } else {
        PressStep::Fetch
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessEnd {
    Ordinary,
    TimedOut,
    MissingService,
}

// Rule — A named missing service is actionable. Only the deadline of a waiting operation is an access timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures access_end_rule(waiting, missing, deadline, result)
))]
pub fn access_end(waiting: bool, missing: bool, deadline: bool) -> AccessEnd {
    if missing {
        AccessEnd::MissingService
    } else if waiting && deadline {
        AccessEnd::TimedOut
    } else {
        AccessEnd::Ordinary
    }
}

// Rule — A signed submission may recheck only the next generation of the same owner's retained handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures recheck_handle_rule(same_owner, same_incarnation, same_handle, before, after, result)
))]
pub fn recheck_handle(
    same_owner: bool,
    same_incarnation: bool,
    same_handle: bool,
    before: u64,
    after: u64,
) -> bool {
    same_owner && same_incarnation && same_handle && before < u64::MAX && after == before + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingOffer {
    Offered,
    Off,
    Fault,
}

// Rule — Only the missing input response confirms the exchange. Retry only transport failures, throttling and server faults.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures binding_offer_rule(status, code, result)
))]
pub fn binding_offer(status: Option<u16>, code: Option<&str>) -> BindingOffer {
    match (status, code) {
        (Some(400), Some(name)) if name == "invalid_request" => BindingOffer::Offered,
        (None, _) => BindingOffer::Fault,
        (Some(status), _) if status == 429 || (500 <= status && status <= 599) => {
            BindingOffer::Fault
        }
        _ => BindingOffer::Off,
    }
}

#[derive(Clone, Copy)]
pub enum KeyObservation {
    Renewed {
        off: bool,
        original: bool,
        live: bool,
        confirmed: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    KeepFailure,
    MissingAuthority,
    RetryPreparation,
    Wait,
    ConfirmOffer,
}

pub fn key_access(observation: KeyObservation) -> KeyAction {
    use KeyAction::*;
    match observation {
        KeyObservation::Renewed {
            off,
            original,
            live,
            confirmed,
        } => {
            if off && original {
                KeepFailure
            } else if live {
                RetryPreparation
            } else if off {
                MissingAuthority
            } else if confirmed {
                Wait
            } else {
                ConfirmOffer
            }
        }
    }
}
