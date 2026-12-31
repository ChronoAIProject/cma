//! Public operator money and admission failure rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admin_money_failure_rules_spec.rs");

// HTTP statuses follow RFC 9110 §15.
pub type MoneyProblem = (u16, &'static str, &'static str, &'static str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdminCoreFailure<D> {
    AdmissionPaused,
    AdmissionControlWritesUnavailable,
    AdmissionCeilingsWritesUnavailable,
    ModelBudgetWritesUnavailable,
    Forbidden,
    InvalidRequest(D),
    InvalidPressurePolicy,
    InvalidState,
    ServiceNotGranted,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsFailure<F> {
    Body(u16, &'static str, &'static str, &'static str),
    NotAnOperator,
    Invalid(Option<F>),
    Conflict,
    BudgetWritesUnavailable,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsBodyKind {
    Syntax,
    MissingMediaType,
    Other,
}

/// Preserve the body decoder's status and typed public refusal. A 413 is
/// distinguished from other invalid settings bodies after syntax/media checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_body_failure_rule(kind, status, result)))]
pub fn settings_body_failure<F>(kind: SettingsBodyKind, status: u16) -> SettingsFailure<F> {
    match kind {
        SettingsBodyKind::Syntax => SettingsFailure::Body(
            status,
            "malformed-json",
            "The request body is not valid JSON.",
            "malformed_json",
        ),
        SettingsBodyKind::MissingMediaType => SettingsFailure::Body(
            status,
            "unsupported-media-type",
            "The request must use the application/json media type.",
            "unsupported_media_type",
        ),
        SettingsBodyKind::Other if status == 413 => SettingsFailure::Body(
            status,
            "request-too-large",
            "The request body exceeds what this service accepts.",
            "request_too_large",
        ),
        SettingsBodyKind::Other => SettingsFailure::Invalid(None),
    }
}

/// Platform settings distinguish authority, conflicts, disabled money writes and invalid input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_core_failure_rule(reason, result)))]
pub fn settings_core_failure<D, F>(reason: AdminCoreFailure<D>) -> SettingsFailure<F> {
    match reason {
        AdminCoreFailure::ModelBudgetWritesUnavailable => SettingsFailure::BudgetWritesUnavailable,
        AdminCoreFailure::Forbidden => SettingsFailure::NotAnOperator,
        AdminCoreFailure::InvalidRequest(_) | AdminCoreFailure::InvalidPressurePolicy => {
            SettingsFailure::Invalid(None)
        }
        AdminCoreFailure::InvalidState => SettingsFailure::Conflict,
        _ => SettingsFailure::Unavailable,
    }
}

/// Return the original settings failure metadata and unknown field, if any.
/// An absent result delegates to the common operator-authority response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_response_rule(failure, result)))]
pub fn settings_response<F>(failure: SettingsFailure<F>) -> Option<(MoneyProblem, Option<F>)> {
    match failure {
        SettingsFailure::NotAnOperator => None,
        SettingsFailure::Body(status, slug, detail, code) => {
            Some(((status, slug, detail, code), None))
        }
        SettingsFailure::Invalid(field) => Some((
            (
                422,
                "invalid-request",
                "The JSON body does not match the platform settings contract.",
                "invalid_request",
            ),
            field,
        )),
        SettingsFailure::Conflict => Some((
            (
                409,
                "settings-conflict",
                "Platform settings changed before this operation completed.",
                "settings_conflict",
            ),
            None,
        )),
        SettingsFailure::Unavailable => Some((
            (
                503,
                "settings-unavailable",
                "Platform settings could not be read or changed.",
                "settings_unavailable",
            ),
            None,
        )),
        SettingsFailure::BudgetWritesUnavailable => Some((
            (
                503,
                "model-budget-writes-unavailable",
                "Saving spend controls is not available yet.",
                "model_budget_writes_unavailable",
            ),
            None,
        )),
    }
}

/// Find the first declared field carrying the exact supplied name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_field_index_rule(name, names, result)))]
pub fn settings_field_index(name: &str, names: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index] == name {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Refuse an observed unknown settings field before typed decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_unknown_guard_rule(unknown, result)))]
pub fn settings_unknown_guard<F>(unknown: Option<F>) -> Result<(), F> {
    match unknown {
        Some(field) => Err(field),
        None => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SpendFailure<D> {
    NotAnOperator,
    Invalid(Option<D>),
    WritesUnavailable,
    Unavailable,
}

/// A spend read requires a configured service before it can ask the service for authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_read_service_rule(service, result)))]
pub fn spend_read_service<S, D>(service: Option<S>) -> Result<S, SpendFailure<D>> {
    match service {
        Some(service) => Ok(service),
        None => Err(SpendFailure::Unavailable),
    }
}

/// Preserve an invalid accounting request's exact supplied detail and the other spend refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_core_failure_rule(reason, result)))]
pub fn spend_core_failure<D>(reason: AdminCoreFailure<D>) -> SpendFailure<D> {
    match reason {
        AdminCoreFailure::Forbidden => SpendFailure::NotAnOperator,
        AdminCoreFailure::ModelBudgetWritesUnavailable => SpendFailure::WritesUnavailable,
        AdminCoreFailure::InvalidRequest(detail) => SpendFailure::Invalid(Some(detail)),
        _ => SpendFailure::Unavailable,
    }
}

/// Preserve a supplied invalid-observation detail; use the fixed text only on its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_response_rule(failure, result)))]
pub fn spend_response<D>(failure: SpendFailure<D>) -> Option<(MoneyProblem, Option<D>)> {
    match failure {
        SpendFailure::NotAnOperator => None,
        SpendFailure::Invalid(detail) => Some((
            (
                422,
                "invalid-request",
                "The observation does not match the platform spend contract.",
                "invalid_request",
            ),
            detail,
        )),
        SpendFailure::WritesUnavailable => Some((
            (
                503,
                "model-budget-writes-unavailable",
                "Saving spend controls is not available yet.",
                "model_budget_writes_unavailable",
            ),
            None,
        )),
        SpendFailure::Unavailable => Some((
            (
                503,
                "platform-spend-unavailable",
                "Platform spend accounting could not be read or changed.",
                "platform_spend_unavailable",
            ),
            None,
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionSurface {
    Control,
    Ceilings,
    PendingHomes,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionReply {
    NotAnOperator,
    ControlWritesUnavailable,
    Problem(MoneyProblem, Option<u16>),
}

/// Keep the exact surface-specific operator guidance, including conflict recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_failure_rule(surface, reason, result)))]
pub fn admission_failure<D>(
    surface: AdmissionSurface,
    reason: AdminCoreFailure<D>,
) -> AdmissionReply {
    use AdminCoreFailure as Core;
    use AdmissionReply::*;
    use AdmissionSurface::*;
    match (surface,reason) {
        (_,Core::Forbidden) => NotAnOperator,
        (Control,Core::AdmissionControlWritesUnavailable) => ControlWritesUnavailable,
        (Ceilings | PendingHomes, Core::AdmissionCeilingsWritesUnavailable) => Problem((503,"admission-ceilings-writes-unavailable","Saving admission ceilings is not available yet.","admission_ceilings_writes_unavailable"), if matches!(surface, PendingHomes) { Some(60) } else { None }),
        (Control,Core::InvalidRequest(_)) => Problem((422,"invalid-admission-control","Supply a bounded reason and the expected admission revision.","invalid_request"), None),
        (Ceilings,Core::InvalidRequest(_)) => Problem((422,"invalid-admission-ceilings","Supply valid ceilings, a bounded reason and the expected ceilings revision.","invalid_request"), None),
        (PendingHomes,Core::InvalidRequest(_)) => Problem((422,"invalid-pending-homes-reconciliation","Supply a bounded reason and a nonnegative observed pending count.","invalid_request"), None),
        (Control,Core::InvalidState) => Problem((409,"admission-control-conflict","Admission control changed. Read the current state before issuing a new command.","admission_control_conflict"), None),
        (Ceilings,Core::InvalidState) => Problem((409,"admission-ceilings-conflict","Admission ceilings changed. Read the current state before issuing a new command.","admission_ceilings_conflict"), None),
        (PendingHomes,Core::InvalidState) => Problem((409,"pending-homes-conflict","The pending home counter changed. Read the current state before issuing a new command.","pending_homes_conflict"), None),
        (Control,_) => Problem((503,"admission-control-unavailable","Admission control could not be read or changed. Read the current state before retrying an uncertain command.","admission_control_unavailable"), None),
        (Ceilings,_) => Problem((503,"admission-ceilings-unavailable","Admission ceilings could not be read or changed. Read the current state before retrying an uncertain command.","admission_ceilings_unavailable"), None),
        (PendingHomes,_) => Problem((503,"pending-homes-unavailable","Pending homes could not be reconciled. Read the current state before retrying an uncertain command.","pending_homes_unavailable"), Some(60)),
    }
}
