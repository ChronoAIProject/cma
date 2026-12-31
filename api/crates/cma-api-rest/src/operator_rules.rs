//! Ordered REST operator admission and destructive command selections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operator_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OperatorServiceError<E> {
    Authority(E),
    Unavailable,
}

/// The capability outcome is applied before probing an operator service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_service_rule(authority, service, result)))]
pub fn operator_service<S, E>(
    authority: Result<(), E>,
    service: Option<S>,
) -> Result<S, OperatorServiceError<E>> {
    if let Err(error) = authority {
        return Err(OperatorServiceError::Authority(error));
    }
    match service {
        Some(service) => Ok(service),
        None => Err(OperatorServiceError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OperatorBodyError<E, B> {
    Authority(E),
    Body(B),
}

/// The capability refusal precedes the observed decoding refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_body_rule(authority, body, result)))]
pub fn operator_body<B, E, BE>(
    authority: Result<(), E>,
    body: Result<B, BE>,
) -> Result<B, OperatorBodyError<E, BE>> {
    if let Err(error) = authority {
        return Err(OperatorBodyError::Authority(error));
    }
    match body {
        Ok(body) => Ok(body),
        Err(error) => Err(OperatorBodyError::Body(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OperatorKeyedError<E, K, B> {
    Authority(E),
    Key(K),
    Body(B),
    Unavailable,
}

/// Warm-pool commands apply capability, operation key, body, then service
/// availability, exactly in the order of their public refusal precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_keyed_rule(authority, key, body, service, result)))]
pub fn operator_keyed<K, B, S, E, KE, BE>(
    authority: Result<(), E>,
    key: Result<K, KE>,
    body: Result<B, BE>,
    service: Option<S>,
) -> Result<(K, B, S), OperatorKeyedError<E, KE, BE>> {
    if let Err(error) = authority {
        return Err(OperatorKeyedError::Authority(error));
    }
    let key = match key {
        Ok(key) => key,
        Err(error) => return Err(OperatorKeyedError::Key(error)),
    };
    let body = match body {
        Ok(body) => body,
        Err(error) => return Err(OperatorKeyedError::Body(error)),
    };
    match service {
        Some(service) => Ok((key, body, service)),
        None => Err(OperatorKeyedError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OperatorAdmissionCommand<R> {
    Stop { revision: u64, reason: R },
    Resume { revision: u64, reason: R },
}

/// Retain the exact requested revision and reason when selecting Stop or Resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_admission_command_rule(stopped, revision, reason, result)))]
pub fn operator_admission_command<R>(
    stopped: bool,
    revision: u64,
    reason: R,
) -> OperatorAdmissionCommand<R> {
    if stopped {
        OperatorAdmissionCommand::Stop { revision, reason }
    } else {
        OperatorAdmissionCommand::Resume { revision, reason }
    }
}

/// The REST Sandbox event route admits at most 200 entries and defaults only
/// omitted values to 200 and zero respectively.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_event_page_rule(after, limit, result)))]
pub fn sandbox_event_page(after: Option<u64>, limit: Option<u16>) -> Option<(u64, u16)> {
    let limit = limit.unwrap_or(200);
    if limit == 0 || limit > 200 {
        return None;
    }
    Some((after.unwrap_or(0), limit))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProfileRetirement<T> {
    Agent(T),
    Workspace(T),
    Sandbox(T),
}

/// Retirement admits the three named Profile kinds with the exact original ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_retirement_rule(kind, id, result)))]
pub fn profile_retirement<T>(kind: &str, id: T) -> Option<ProfileRetirement<T>> {
    if kind == "agent" {
        Some(ProfileRetirement::Agent(id))
    } else if kind == "workspace" {
        Some(ProfileRetirement::Workspace(id))
    } else if kind == "sandbox" {
        Some(ProfileRetirement::Sandbox(id))
    } else {
        None
    }
}

/// A present operator operation key must contain exactly the permitted visible
/// ASCII bytes; an absent field remains absent for an optional keyed route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_operator_key_rule(value, result)))]
pub fn optional_operator_key(value: Option<&[u8]>) -> bool {
    match value {
        Some(value) => crate::operator_key_valid(value),
        None => true,
    }
}

// HTTP successful response statuses: RFC 9110 §§15.3.1 and 15.3.3.
/// Settled commands replay as OK; still-running or newly admitted commands are Accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_write_status_rule(accepted, result)))]
pub fn operator_write_status(accepted: bool) -> u16 {
    if accepted {
        202
    } else {
        200
    }
}
