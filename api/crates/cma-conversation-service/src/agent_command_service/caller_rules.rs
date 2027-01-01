//! Who may use the command service, with which credential and for how long.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("caller_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Credential {
    Retained,
    Delegated,
    Binding,
    Independent,
    IdentityProxy,
    RequestBoundRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Caller {
    Human,
    Api,
    /// An API client that acts under a delegation of the subject.
    DelegatedApi,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interface {
    UserInterface,
    Api,
    Trigger,
    Onboarding,
    Channel,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Custody {
    Admission,
    Receipt,
}

// Rule — Only a valid principal that stands for one ordinary subject may use the service.
#[cfg_attr(verus_keep_ghost, verus_spec(known => ensures known_caller_rule(valid, subject, known)))]
pub fn known_caller(valid: bool, subject: Option<&str>) -> bool {
    valid && subject.is_some()
}

// Rule — A delegated API client submits a command only through the API.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures submission_interface_rule(caller, interface, allowed)))]
pub fn submission_interface(caller: Caller, interface: Interface) -> bool {
    !matches!(caller, Caller::DelegatedApi) || matches!(interface, Interface::Api)
}

// Rule — A receipt belongs to the interface that admitted its command.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_interface_rule(saved, asked, same)))]
pub fn same_interface(saved: Interface, asked: Interface) -> bool {
    match saved {
        Interface::UserInterface => matches!(asked, Interface::UserInterface),
        Interface::Api => matches!(asked, Interface::Api),
        Interface::Trigger => matches!(asked, Interface::Trigger),
        Interface::Onboarding => matches!(asked, Interface::Onboarding),
        Interface::Channel => matches!(asked, Interface::Channel),
    }
}

// Rule — A lookup with an independent credential reads under receipt authority, and every other one under admission authority.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures lookup_custody_rule(credential, custody)))]
pub fn lookup_custody(credential: Credential) -> Custody {
    match credential {
        Credential::Independent => Custody::Receipt,
        _ => Custody::Admission,
    }
}

// Rule — A delegated, a binding and a read-only credential never see the queued interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(offered => ensures send_now_credential_rule(credential, offered)))]
pub fn send_now_credential(credential: Credential) -> bool {
    matches!(
        credential,
        Credential::Retained | Credential::Independent | Credential::IdentityProxy
    )
}

// Rule — A control receipt is not read with a binding, an identity proxy or a read-only credential.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures receipt_credential_rule(credential, allowed)))]
pub fn receipt_credential(credential: Credential) -> bool {
    !matches!(
        credential,
        Credential::Binding | Credential::IdentityProxy | Credential::RequestBoundRead
    )
}

// Rule — The authority of an independent credential is checked again after the resource, because it can end while the resource is read.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures rechecks_authority_last_rule(credential, last)))]
pub fn rechecks_authority_last(credential: Credential) -> bool {
    matches!(credential, Credential::Independent)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadEnd {
    /// The credential has ended. Its caller learns nothing.
    Expired,
    Late,
    InTime,
}

// Rule — A read whose credential has ended is refused, also when the read itself is late. The times are what is left in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures read_end_rule(credential, read, end)))]
pub fn read_end(credential: Option<u128>, read: u128) -> ReadEnd {
    match credential {
        Some(0) => ReadEnd::Expired,
        _ if read == 0 => ReadEnd::Late,
        _ => ReadEnd::InTime,
    }
}

/// Two ends of a piece of work. Of two given ends, how long the left one comes after the right one in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ends {
    Open,
    Left,
    Right,
    Both { left_after_right: u128 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FirstEnd {
    Open,
    Left,
    Right,
}

// Rule — Work ends at the earlier of its two ends. Without any end it stays open.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_end_rule(ends, first)))]
pub fn first_end(ends: Ends) -> FirstEnd {
    match ends {
        Ends::Open => FirstEnd::Open,
        Ends::Left
        | Ends::Both {
            left_after_right: 0,
        } => FirstEnd::Left,
        Ends::Right | Ends::Both { .. } => FirstEnd::Right,
    }
}

// Rule — An observed Agent revision starts at one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observed_revision_rule(revision, valid)))]
pub fn observed_revision(revision: Option<u64>) -> bool {
    match revision {
        Some(revision) => revision != 0,
        None => true,
    }
}

// Rule — A requested model must be the model that the Agent has selected.
#[cfg_attr(verus_keep_ghost, verus_spec(offered => ensures offered_model_rule(requested, selected, offered)))]
pub fn offered_model(requested: Option<&str>, selected: Option<&str>) -> bool {
    match (requested, selected) {
        (None, _) => true,
        (Some(requested), Some(selected)) => requested == selected,
        (Some(_), None) => false,
    }
}
