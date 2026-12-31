//! Closed Sandbox lifecycle failure metadata and funding diagnostic conversion.
use super::failure_rules;
use crate::funding::FundingError;
use layer2_core::sandbox::{work_retry::WorkRetryFailure, TypedFailure};

#[derive(Debug, Clone)]
pub struct WorkerFailure {
    pub(super) class: &'static str,
    pub(super) detail: String,
    retryable: bool,
    pub(super) retry_kind: WorkRetryFailure,
    pub(super) native_claim_pending: bool,
    pub(super) startup_hold: bool,
}

impl WorkerFailure {
    // formal: blocked — Allocate a sanitized fixed retry class | failure_worker::failure_class_rule
    pub fn retryable(detail: &str) -> Self {
        Self::new("retryable_transient", detail, true)
    }

    // formal: blocked — Allocate the fixed waiting class and preserve its retry kind | failure_worker::failure_class_rule
    pub fn waiting(detail: &str) -> Self {
        Self::retryable(detail).with_retry_kind(WorkRetryFailure::Waiting)
    }

    // formal: blocked — Retain the supplied retry kind in the owned failure | failure_worker::failure_class_rule
    pub fn with_retry_kind(mut self, kind: WorkRetryFailure) -> Self {
        self.retry_kind = kind;
        self
    }

    // formal: no decision — Return the stored retry kind
    pub fn retry_kind(&self) -> WorkRetryFailure {
        self.retry_kind
    }

    // formal: blocked — Allocate the fixed exhausted resource class | failure_worker::failure_class_rule
    pub fn resource_quota(detail: &str) -> Self {
        Self::new("resource_quota", detail, false)
    }

    // formal: blocked — Allocate the fixed validation refusal class | failure_worker::failure_class_rule
    pub fn terminal_validation(detail: &str) -> Self {
        Self::new("terminal_validation", detail, false)
    }

    // formal: blocked — Allocate the fixed security refusal class | failure_worker::failure_class_rule
    pub fn terminal_security(detail: &str) -> Self {
        Self::new("terminal_security", detail, false)
    }

    // formal: blocked — Allocate the fixed service refusal class | failure_worker::failure_class_rule
    pub fn service_not_granted(service: &str) -> Self {
        Self::new("service_not_granted", service, false)
    }

    // formal: core — Project sanitized detail through the proved default retry disposition | worker::failure_rules::initial_retry_is_transient
    pub fn new(class: &'static str, detail: &str, retryable: bool) -> Self {
        Self {
            class,
            detail: safe_detail(detail),
            retryable,
            native_claim_pending: false,
            startup_hold: false,
            retry_kind: match failure_rules::initial_retry_is_transient(retryable) {
                failure_rules::InitialRetry::Transient => WorkRetryFailure::Transient,
                failure_rules::InitialRetry::ExternalAction => WorkRetryFailure::ExternalAction,
            },
        }
    }

    // formal: no decision — Return the stored retry flag
    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    // formal: no decision — Return the retained native claim pending flag.
    pub fn native_claim_pending(&self) -> bool {
        self.native_claim_pending
    }

    // formal: no decision — Return the retained startup hold flag.
    pub fn is_startup_hold(&self) -> bool {
        self.startup_hold
    }

    // formal: core — Apply the exact closed stale-fence rule | worker::failure_rules::stale_fence
    pub fn is_stale_fence(&self) -> bool {
        failure_rules::stale_fence(self.class)
    }

    // formal: blocked — Borrow the stored String through the standard library string projection | failure_worker::failure_class_rule
    pub fn detail(&self) -> &str {
        &self.detail
    }

    // formal: blocked — Allocate the legacy failure record with the same class and detail | failure_worker::failure_class_rule
    pub fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: self.detail.clone(),
        }
    }
}

// formal: blocked — Exact legacy funding error variants, format safe details through the fixed failure constructors | failure_worker::funding_failure_rule
pub fn funding_failure(error: FundingError) -> WorkerFailure {
    match error {
        FundingError::Conflict | FundingError::NotFound | FundingError::RateLimited(_) => {
            WorkerFailure::retryable("prepaid funding recovery is pending")
        }
        FundingError::Retryable(detail) => {
            WorkerFailure::retryable(&format!("prepaid Sandbox funding unavailable: {detail}"))
        }
        FundingError::NotEnrolled => WorkerFailure::resource_quota(
            "paid admission closed; existing funding must finish recovery and settlement",
        ),
        FundingError::Unfunded(detail) => WorkerFailure::resource_quota(&format!(
            "prepaid Sandbox window was not funded: {detail}"
        )),
        FundingError::Invalid(detail) => WorkerFailure::terminal_security(&format!(
            "prepaid Sandbox funding contract invalid: {detail}"
        )),
    }
}

// formal: core — Filter Unicode controls, bound to 256 characters and apply the proved empty diagnostic fallback | worker::failure_rules::use_generic_detail
fn safe_detail(detail: &str) -> String {
    let filtered: Vec<char> = detail
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect();
    if failure_rules::use_generic_detail(&filtered) {
        "lifecycle operation failed".to_owned()
    } else {
        filtered.into_iter().collect()
    }
}
