//! Privacy export outcome, role, record and refusal projections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("export_package_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportTurn<'a> {
    Active,
    Completed(&'a str),
    Failed { at: &'a str, class: &'a str },
    Interrupted(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportTurnMetadata<'a> {
    pub outcome: &'static str,
    pub finished_at: Option<&'a str>,
    pub additional_output_retained: bool,
    pub known_output_gap: bool,
}

/// Project only the public outcome, completion instant and known output availability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_turn_rule(turn, retained, result)))]
pub fn export_turn(turn: ExportTurn<'_>, retained: Option<bool>) -> ExportTurnMetadata<'_> {
    let (outcome, finished_at, known_output_gap) = match turn {
        ExportTurn::Active => ("active", None, false),
        ExportTurn::Completed(at) => ("completed", Some(at), false),
        ExportTurn::Failed { at, class } => {
            ("failed", Some(at), class == "conversation_output_gap")
        }
        ExportTurn::Interrupted(at) => ("interrupted", Some(at), false),
    };
    ExportTurnMetadata {
        outcome,
        finished_at,
        additional_output_retained: retained.unwrap_or(false),
        known_output_gap,
    }
}

/// Owner and Agent transcript roles have distinct public names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ExportRole {
    Owner,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_role_rule(role, result)))]
pub fn export_role(role: ExportRole) -> &'static str {
    match role {
        ExportRole::Owner => "user",
        ExportRole::Agent => "assistant",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RecordWriteError {
    DeliveryLimit,
    Unavailable,
}

/// The bounded writer's I/O refusal is distinct from other serialization failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_record_failure_rule(io_error, result)))]
pub fn export_record_failure(io_error: bool) -> RecordWriteError {
    if io_error {
        RecordWriteError::DeliveryLimit
    } else {
        RecordWriteError::Unavailable
    }
}

/// Each successfully completed record appends a newline before this function
/// is called. The one-MiB writer bound guarantees that the count cannot overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires count < usize::MAX, ensures export_record_count_rule(count, result)))]
pub fn export_record_count(count: usize) -> usize {
    count + 1
}

/// Preserve the exact completed response or its own failure. A timeout uses the supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_deadline_rule(observed, timeout, result)))]
pub fn export_deadline<T, E, D>(observed: Result<Result<T, E>, D>, timeout: E) -> Result<T, E> {
    match observed {
        Ok(result) => result,
        Err(_) => Err(timeout),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExportRefusal<E> {
    Invalid,
    TooLarge,
    OwnerSessionRequired,
    Erasing,
    SourceChanged,
    SourceUnavailable,
    Unavailable,
    Read(E),
}

/// HTTP statuses follow RFC 9110 §15.
/// Preserve the original export refusal metadata or the exact delegated read error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_refusal_rule(reason, result)))]
pub fn export_refusal<E>(reason: ExportRefusal<E>) -> Result<(u16, &'static str, &'static str), E> {
    use ExportRefusal::*;
    Ok(match reason {
        Invalid => (
            400,
            "privacy_export_invalid_page",
            "The export page is invalid.",
        ),
        TooLarge => (
            413,
            "privacy_export_page_too_large",
            "The export page exceeds its delivery limit. Try a smaller page.",
        ),
        OwnerSessionRequired => (
            403,
            "privacy_export_owner_session_required",
            "Sign in as the personal owner to export account data.",
        ),
        Erasing => (
            403,
            "account_deletion_in_progress",
            "Account deletion is in progress.",
        ),
        SourceChanged => (
            409,
            "privacy_export_source_changed",
            "The export source changed. Start a fresh export.",
        ),
        SourceUnavailable => (
            503,
            "privacy_export_source_unavailable",
            "This history cannot currently be exported within the source limits.",
        ),
        Unavailable => (
            503,
            "privacy_export_unavailable",
            "The export could not be prepared.",
        ),
        Read(error) => return Err(error),
    })
}
