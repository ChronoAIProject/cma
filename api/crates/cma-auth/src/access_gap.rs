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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    Create,
    Revive,
    Maintenance,
    Legacy,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum KeyFailure {
    MissingConsent,
    Service,
    Refused(u16),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepositoryNeed {
    PublicWrite,
    PrivateRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum KeyOperation {
    Revive,
    Provision,
    ClaimPrepared,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReviveFailure {
    Waiting,
    Missing,
    Uncertain,
    Unavailable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum KeyObservation<'a> {
    Owner(KeyUse),
    Token {
        usage: KeyUse,
        present: bool,
    },
    Review {
        usage: KeyUse,
        auth: bool,
    },
    Consent {
        missing: bool,
    },
    Offer {
        usage: KeyUse,
        auth: bool,
    },
    Switch {
        off: bool,
    },
    Receipt(Option<bool>),
    Probe(BindingOffer),
    Remembered(Option<bool>),
    Failure {
        usage: KeyUse,
        problem: KeyFailure,
        offered: bool,
        renewed: bool,
        selected: bool,
    },
    Scope(Option<u16>),
    Unauthorized {
        confirmed: bool,
    },
    Renewed {
        off: bool,
        original: bool,
        live: bool,
        confirmed: bool,
    },
    Finish {
        expired: bool,
    },
    Selection {
        effective: Option<(&'a str, &'a str)>,
        initial: Option<(&'a str, &'a str, RepositoryNeed)>,
        github: &'a str,
        broker: bool,
    },
    Broker {
        refused: bool,
        absent: bool,
    },
    Route {
        valid: bool,
        attached: bool,
    },
    Identity {
        operation: &'a str,
        origin: &'a str,
        recorded_operation: Option<&'a str>,
        recorded_origin: Option<&'a str>,
    },
    Confirmation {
        state: Option<&'a str>,
    },
    Write {
        operation: KeyOperation,
        offered: bool,
        missing: bool,
    },
    Matched {
        count: u64,
    },
    Revive {
        failure: ReviveFailure,
        write: Option<Option<bool>>,
    },
    Outcome {
        state: Option<&'a str>,
        revive: bool,
        guidance: Option<bool>,
        deadline: bool,
    },
    Parent {
        class: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    MaintenanceOwner,
    PreparationOwner,
    Fingerprint,
    ReviewConsent,
    Prepare,
    Off,
    CheckSwitch,
    ReadReceipt,
    Probe,
    Remember,
    Offered,
    Unavailable,
    KeepFailure,
    MissingAuthority,
    CheckScope,
    Unauthorized,
    ConfirmOffer,
    Renew,
    RetryPreparation,
    Wait,
    RequireScope,
    Ready,
    Unsupported,
    Verify(Option<RepositoryNeed>),
    ServiceNotGranted,
    InvalidRoute,
    InvalidRepository,
    Current,
    Ignore,
    Record {
        status: &'static str,
        state: &'static str,
        before: &'static str,
        reserved: &'static str,
        protected: Option<&'static str>,
        require_lease: bool,
    },
    Saved,
    Note,
    LostClaim,
    RetryAfter(u64),
    Fatal,
    ReadGuidance,
    End(AccessEnd),
}

// Rule — Confirm an offer before waiting, renew at most once before dispatch and keep evidence within the active admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_access_rule(observation, result)))]
pub fn key_access(observation: KeyObservation<'_>) -> KeyAction {
    use KeyAction::*;
    use KeyObservation as O;
    match observation {
        O::Owner(KeyUse::Maintenance) => MaintenanceOwner,
        O::Owner(_) => PreparationOwner,
        O::Token { present: false, .. } => ConfirmOffer,
        O::Token {
            usage: KeyUse::Legacy,
            ..
        } => Prepare,
        O::Token { .. } => Fingerprint,
        O::Review {
            usage: KeyUse::Revive,
            auth: true,
        } => ReviewConsent,
        O::Review { .. } => Prepare,
        O::Consent { missing: true } => KeepFailure,
        O::Consent { missing: false } => Prepare,
        O::Offer {
            usage: KeyUse::Create | KeyUse::Revive,
            auth: true,
        } => CheckSwitch,
        O::Offer { .. } | O::Switch { off: true } => Off,
        O::Switch { off: false } => ReadReceipt,
        O::Receipt(Some(true)) | O::Remembered(Some(true)) => Offered,
        O::Receipt(Some(false)) => Probe,
        O::Probe(BindingOffer::Offered) => Remember,
        O::Probe(BindingOffer::Off) => Off,
        O::Receipt(None) | O::Probe(BindingOffer::Fault) | O::Remembered(_) => Unavailable,
        O::Failure {
            usage,
            problem,
            offered,
            renewed,
            selected,
        } => {
            let lifecycle = matches!(usage, KeyUse::Create | KeyUse::Revive);
            match problem {
                KeyFailure::MissingConsent if lifecycle && offered && !renewed => Renew,
                KeyFailure::Service if lifecycle && offered && selected => CheckScope,
                KeyFailure::Refused(401) if lifecycle => Unauthorized,
                _ => KeepFailure,
            }
        }
        O::Scope(Some(401)) => Unauthorized,
        O::Scope(_) => KeepFailure,
        O::Unauthorized { confirmed: false } => ConfirmOffer,
        O::Unauthorized { confirmed: true } => Offered,
        O::Renewed {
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
        O::Finish { expired: true } => RequireScope,
        O::Finish { expired: false } => Ready,
        O::Selection {
            effective: None, ..
        } => Prepare,
        O::Selection {
            effective: Some((service, id)),
            initial,
            github,
            broker,
        } => {
            if service != github {
                Unsupported
            } else if !broker {
                Unavailable
            } else {
                match initial {
                    Some((original, connection, need))
                        if original == service && connection == id =>
                    {
                        Verify(Some(need))
                    }
                    _ => Verify(None),
                }
            }
        }
        O::Broker { refused, absent } => {
            if refused || absent {
                ServiceNotGranted
            } else {
                Unavailable
            }
        }
        O::Route { valid: true, .. } => Ready,
        O::Route { attached: true, .. } => InvalidRepository,
        O::Route { .. } => InvalidRoute,
        O::Identity {
            operation,
            origin,
            recorded_operation: Some(id),
            recorded_origin: Some(fence),
        } if operation == id && origin == fence => Current,
        O::Identity { .. } => Ignore,
        O::Confirmation { state: Some(s) } if s == "waiting" || s == "offered" => Offered,
        O::Confirmation { .. } => Off,
        O::Write {
            operation,
            offered,
            missing,
        } => {
            let status = match operation {
                KeyOperation::Revive => "reviving",
                KeyOperation::Provision if !missing => "provisioning",
                KeyOperation::ClaimPrepared if !missing => "provisioning",
                _ => return Ignore,
            };
            if offered && missing {
                return Ignore;
            }
            Record {
                status,
                state: if offered {
                    "offered"
                } else if missing {
                    "missing"
                } else {
                    "waiting"
                },
                before: "$lt",
                reserved: "reserved",
                protected: if offered { Some("waiting") } else { None },
                require_lease: true,
            }
        }
        O::Matched { count: 1 } => Saved,
        O::Matched { .. } => Ignore,
        O::Revive { failure, write } => match failure {
            ReviveFailure::Uncertain | ReviveFailure::Unavailable => RetryAfter(1),
            ReviveFailure::Other => Fatal,
            ReviveFailure::Waiting | ReviveFailure::Missing => match write {
                None => Note,
                Some(Some(false)) => LostClaim,
                Some(Some(true)) if matches!(failure, ReviveFailure::Missing) => Fatal,
                _ => RetryAfter(1),
            },
        },
        O::Outcome {
            state,
            revive,
            guidance,
            deadline,
        } => {
            let waiting = matches!(state, Some(s) if s == "waiting");
            let missing = matches!(state, Some(s) if s == "missing");
            if revive && missing && guidance.is_none() {
                ReadGuidance
            } else {
                End(access_end(
                    waiting,
                    revive && missing && matches!(guidance, Some(true)),
                    deadline,
                ))
            }
        }
        O::Parent { class: Some(c) } if c == "sandbox_create_access_timeout" => {
            End(AccessEnd::TimedOut)
        }
        O::Parent { .. } => End(AccessEnd::Ordinary),
    }
}
