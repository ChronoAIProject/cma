//! Boundary tests for the labels and counters of failed requests.
use std::collections::BTreeSet;

use cma_sandbox_domain::agent::lifecycle::flag_unset;
use cma_sandbox_domain::dependency_diagnostics::response_integrity::bare_file_name;
use cma_sandbox_domain::dependency_diagnostics::{
    counter_index, dependency_entry, keep_first, operation_entry, reason_entry,
    reported_failure, Dependency, Failure, Operation, Reason, COUNTERS,
};
use cma_sandbox_domain::lifecycle_metadata::SandboxLifecycleMetadata;

const OPERATIONS: [(Operation, &str); 3] = [
    (Operation::Authentication, "authentication"),
    (Operation::FileContent, "file_content"),
    (Operation::ModelList, "model_list"),
];

const DEPENDENCIES: [(Dependency, &str); 6] = [
    (Dependency::Local, "local"),
    (Dependency::Storage, "storage"),
    (Dependency::IdentityProvider, "identity_provider"),
    (Dependency::Runtime, "runtime"),
    (Dependency::ModelGateway, "model_gateway"),
    (
        Dependency::AuthenticationAuthority,
        "authentication_authority",
    ),
];

const REASONS: [(Reason, &str); 25] = [
    (Reason::Unavailable, "unavailable"),
    (Reason::Corrupt, "corrupt"),
    (Reason::Capacity, "capacity"),
    (Reason::VerificationDeadline, "verification_deadline"),
    (Reason::Timeout, "timeout"),
    (Reason::Connection, "connection"),
    (Reason::BadGateway, "http_502"),
    (Reason::UpstreamUnavailable, "http_503"),
    (Reason::RateLimited, "http_429"),
    (Reason::UnexpectedStatus, "http_other"),
    (Reason::Transport, "transport"),
    (Reason::BodyTimeout, "body_timeout"),
    (Reason::InvalidEvidence, "invalid_evidence"),
    (Reason::Configuration, "configuration"),
    (Reason::AuthorityChanged, "authority_changed"),
    (Reason::CredentialMissing, "credential_missing"),
    (Reason::CredentialExpired, "credential_expired"),
    (Reason::CredentialMismatch, "credential_mismatch"),
    (Reason::ScopeMissing, "scope_missing"),
    (Reason::ResponseTooLarge, "response_too_large"),
    (Reason::ResponseBody, "response_body"),
    (Reason::RuntimeLedgerHold, "runtime_ledger_hold"),
    (Reason::InputAuthority, "input_authority"),
    (Reason::PromptNotWritten, "prompt_not_written"),
    (Reason::Unknown, "unknown"),
];

#[test]
fn each_operation_keeps_its_label() {
    for (operation, label) in OPERATIONS {
        assert_eq!(operation_entry(operation), (operation as usize, label));
        assert_eq!(operation.label(), label);
    }
}

#[test]
fn each_dependency_keeps_its_label() {
    for (dependency, label) in DEPENDENCIES {
        assert_eq!(dependency_entry(dependency), (dependency as usize, label));
        assert_eq!(dependency.label(), label);
    }
}

#[test]
fn each_reason_keeps_its_label() {
    for (reason, label) in REASONS {
        assert_eq!(reason_entry(reason), (reason as usize, label));
        assert_eq!(reason.label(), label);
    }
}

#[test]
fn each_failure_has_its_own_counter() {
    let mut used = BTreeSet::new();
    for (operation, _) in OPERATIONS {
        for (dependency, _) in DEPENDENCIES {
            for (reason, _) in REASONS {
                let index = counter_index(operation, Failure::new(dependency, reason));
                let place = (operation as usize * DEPENDENCIES.len() + dependency as usize)
                    * REASONS.len()
                    + reason as usize;
                assert_eq!(index, place, "{operation:?} {dependency:?} {reason:?}");
                assert!(used.insert(index));
            }
        }
    }
    assert_eq!((used.len(), used.last()), (COUNTERS, Some(&(COUNTERS - 1))));
}

#[test]
fn a_failure_without_a_cause_is_unknown() {
    let known = Failure::new(Dependency::Storage, Reason::Corrupt);
    assert_eq!(reported_failure(Some(known)), known);
    let unknown = Failure::new(Dependency::Local, Reason::Unknown);
    assert_eq!(reported_failure(None), unknown);
}

#[test]
fn the_first_value_stays() {
    assert_eq!(keep_first(Some(1), 2), 1);
    assert_eq!(keep_first(None, 2), 2);
}

#[test]
fn a_source_path_is_never_kept() {
    for name in ["stream.rs", "", "é.rs", "a b", "..", "stream.rs:12"] {
        assert_eq!(bare_file_name(name), name);
    }
    for path in [
        "/",
        "\\",
        "/home/stream.rs",
        "src/stream.rs",
        "stream.rs/",
        "C:\\src\\stream.rs",
    ] {
        assert_eq!(bare_file_name(path), "", "{path}");
    }
}

#[test]
fn a_flag_is_left_out_while_it_is_not_set() {
    assert!(flag_unset(&false) && !flag_unset(&true));
    let mut stored = SandboxLifecycleMetadata::<()>::default();
    let written = serde_json::to_value(&stored).unwrap();
    assert!(written.get("unpublished_recovery_attempted").is_none());
    assert!(written.get("checkpoint_epoch_high_water").is_none());
    stored.unpublished_recovery_attempted = true;
    stored.checkpoint_epoch_high_water = 1;
    let written = serde_json::to_value(&stored).unwrap();
    assert_eq!(written["unpublished_recovery_attempted"], true);
    assert_eq!(written["checkpoint_epoch_high_water"], 1);
}
