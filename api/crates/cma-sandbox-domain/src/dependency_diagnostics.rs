//! Content-free attribution carried only through the current request future.
//!
//! Record the first known dependency before an error is projected to a public
//! contract. Only the outer boundary reports a failed request; recovered errors,
//! successful requests and cancelled futures do not increment failure counters.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("dependency_diagnostics_spec.rs");

pub mod response_integrity;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Authentication,
    FileContent,
    ModelList,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dependency {
    Local,
    Storage,
    IdentityProvider,
    Runtime,
    ModelGateway,
    AuthenticationAuthority,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Unavailable,
    Corrupt,
    Capacity,
    VerificationDeadline,
    Timeout,
    Connection,
    BadGateway,
    UpstreamUnavailable,
    RateLimited,
    UnexpectedStatus,
    Transport,
    BodyTimeout,
    InvalidEvidence,
    Configuration,
    AuthorityChanged,
    CredentialMissing,
    CredentialExpired,
    CredentialMismatch,
    ScopeMissing,
    ResponseTooLarge,
    ResponseBody,
    RuntimeLedgerHold,
    InputAuthority,
    PromptNotWritten,
    Unknown,
}

impl Operation {
    // formal: core — Give the label of the operation from its table entry. | dependency_diagnostics::operation_entry
    pub fn label(self) -> &'static str {
        operation_entry(self).1
    }
}

impl Dependency {
    // formal: core — Give the label of the dependency from its table entry. | dependency_diagnostics::dependency_entry
    pub fn label(self) -> &'static str {
        dependency_entry(self).1
    }
}

impl Reason {
    // formal: core — Give the label of the reason from its table entry. | dependency_diagnostics::reason_entry
    pub fn label(self) -> &'static str {
        reason_entry(self).1
    }
}

// Rule — Each operation has its own place in the counters and its own label.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures operation_entry_rule(operation, entry)))]
pub const fn operation_entry(operation: Operation) -> (usize, &'static str) {
    match operation {
        Operation::Authentication => (0, "authentication"),
        Operation::FileContent => (1, "file_content"),
        Operation::ModelList => (2, "model_list"),
    }
}

// Rule — Each dependency has its own place in the counters and its own label.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures dependency_entry_rule(dependency, entry)))]
pub const fn dependency_entry(dependency: Dependency) -> (usize, &'static str) {
    match dependency {
        Dependency::Local => (0, "local"),
        Dependency::Storage => (1, "storage"),
        Dependency::IdentityProvider => (2, "identity_provider"),
        Dependency::Runtime => (3, "runtime"),
        Dependency::ModelGateway => (4, "model_gateway"),
        Dependency::AuthenticationAuthority => (5, "authentication_authority"),
    }
}

// Rule — Each reason has its own place in the counters and its own label.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures reason_entry_rule(reason, entry)))]
pub const fn reason_entry(reason: Reason) -> (usize, &'static str) {
    match reason {
        Reason::Unavailable => (0, "unavailable"),
        Reason::Corrupt => (1, "corrupt"),
        Reason::Capacity => (2, "capacity"),
        Reason::VerificationDeadline => (3, "verification_deadline"),
        Reason::Timeout => (4, "timeout"),
        Reason::Connection => (5, "connection"),
        Reason::BadGateway => (6, "http_502"),
        Reason::UpstreamUnavailable => (7, "http_503"),
        Reason::RateLimited => (8, "http_429"),
        Reason::UnexpectedStatus => (9, "http_other"),
        Reason::Transport => (10, "transport"),
        Reason::BodyTimeout => (11, "body_timeout"),
        Reason::InvalidEvidence => (12, "invalid_evidence"),
        Reason::Configuration => (13, "configuration"),
        Reason::AuthorityChanged => (14, "authority_changed"),
        Reason::CredentialMissing => (15, "credential_missing"),
        Reason::CredentialExpired => (16, "credential_expired"),
        Reason::CredentialMismatch => (17, "credential_mismatch"),
        Reason::ScopeMissing => (18, "scope_missing"),
        Reason::ResponseTooLarge => (19, "response_too_large"),
        Reason::ResponseBody => (20, "response_body"),
        Reason::RuntimeLedgerHold => (21, "runtime_ledger_hold"),
        Reason::InputAuthority => (22, "input_authority"),
        Reason::PromptNotWritten => (23, "prompt_not_written"),
        Reason::Unknown => (24, "unknown"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub dependency: Dependency,
    pub reason: Reason,
}

impl Failure {
    // formal: no decision — Keep the dependency and the reason.
    pub const fn new(dependency: Dependency, reason: Reason) -> Self {
        Self { dependency, reason }
    }
}

/// One counter for each operation, dependency and reason.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COUNTERS: usize = 450;

// Rule — The first value that was recorded stays.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures keep_first_rule(kept, next, first)))]
pub fn keep_first<T: Copy>(kept: Option<T>, next: T) -> T {
    match kept {
        Some(first) => first,
        None => next,
    }
}

// Rule — A request that failed without a recorded cause counts as an unknown local failure.
#[cfg_attr(verus_keep_ghost, verus_spec(reported => ensures reported_failure_rule(failure, reported)))]
pub const fn reported_failure(failure: Option<Failure>) -> Failure {
    match failure {
        Some(failure) => failure,
        None => Failure {
            dependency: Dependency::Local,
            reason: Reason::Unknown,
        },
    }
}

// Rule — Each operation, dependency and reason together have one counter inside the table.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures counter_index_rule(operation, failure, index)))]
pub const fn counter_index(operation: Operation, failure: Failure) -> usize {
    let (operation, _) = operation_entry(operation);
    let (dependency, _) = dependency_entry(failure.dependency);
    let (reason, _) = reason_entry(failure.reason);
    (operation * 6 + dependency) * 25 + reason
}
