verus! {

pub open spec fn operation_place(operation: Operation) -> int {
    match operation {
        Operation::Authentication => 0,
        Operation::FileContent => 1,
        Operation::ModelList => 2,
    }
}

pub open spec fn operation_entry_rule(operation: Operation, entry: (usize, &str)) -> bool {
    &&& entry.0 == operation_place(operation)
    &&& match operation {
        Operation::Authentication => entry.1@ == "authentication"@,
        Operation::FileContent => entry.1@ == "file_content"@,
        Operation::ModelList => entry.1@ == "model_list"@,
    }
}

pub open spec fn dependency_place(dependency: Dependency) -> int {
    match dependency {
        Dependency::Local => 0,
        Dependency::Storage => 1,
        Dependency::IdentityProvider => 2,
        Dependency::Runtime => 3,
        Dependency::ModelGateway => 4,
        Dependency::AuthenticationAuthority => 5,
    }
}

pub open spec fn dependency_entry_rule(dependency: Dependency, entry: (usize, &str)) -> bool {
    &&& entry.0 == dependency_place(dependency)
    &&& match dependency {
        Dependency::Local => entry.1@ == "local"@,
        Dependency::Storage => entry.1@ == "storage"@,
        Dependency::IdentityProvider => entry.1@ == "identity_provider"@,
        Dependency::Runtime => entry.1@ == "runtime"@,
        Dependency::ModelGateway => entry.1@ == "model_gateway"@,
        Dependency::AuthenticationAuthority => entry.1@ == "authentication_authority"@,
    }
}

pub open spec fn reason_place(reason: Reason) -> int {
    match reason {
        Reason::Unavailable => 0,
        Reason::Corrupt => 1,
        Reason::Capacity => 2,
        Reason::VerificationDeadline => 3,
        Reason::Timeout => 4,
        Reason::Connection => 5,
        Reason::BadGateway => 6,
        Reason::UpstreamUnavailable => 7,
        Reason::RateLimited => 8,
        Reason::UnexpectedStatus => 9,
        Reason::Transport => 10,
        Reason::BodyTimeout => 11,
        Reason::InvalidEvidence => 12,
        Reason::Configuration => 13,
        Reason::AuthorityChanged => 14,
        Reason::CredentialMissing => 15,
        Reason::CredentialExpired => 16,
        Reason::CredentialMismatch => 17,
        Reason::ScopeMissing => 18,
        Reason::ResponseTooLarge => 19,
        Reason::ResponseBody => 20,
        Reason::RuntimeLedgerHold => 21,
        Reason::InputAuthority => 22,
        Reason::PromptNotWritten => 23,
        Reason::Unknown => 24,
    }
}

pub open spec fn reason_entry_rule(reason: Reason, entry: (usize, &str)) -> bool {
    &&& entry.0 == reason_place(reason)
    &&& match reason {
        Reason::Unavailable => entry.1@ == "unavailable"@,
        Reason::Corrupt => entry.1@ == "corrupt"@,
        Reason::Capacity => entry.1@ == "capacity"@,
        Reason::VerificationDeadline => entry.1@ == "verification_deadline"@,
        Reason::Timeout => entry.1@ == "timeout"@,
        Reason::Connection => entry.1@ == "connection"@,
        Reason::BadGateway => entry.1@ == "http_502"@,
        Reason::UpstreamUnavailable => entry.1@ == "http_503"@,
        Reason::RateLimited => entry.1@ == "http_429"@,
        Reason::UnexpectedStatus => entry.1@ == "http_other"@,
        Reason::Transport => entry.1@ == "transport"@,
        Reason::BodyTimeout => entry.1@ == "body_timeout"@,
        Reason::InvalidEvidence => entry.1@ == "invalid_evidence"@,
        Reason::Configuration => entry.1@ == "configuration"@,
        Reason::AuthorityChanged => entry.1@ == "authority_changed"@,
        Reason::CredentialMissing => entry.1@ == "credential_missing"@,
        Reason::CredentialExpired => entry.1@ == "credential_expired"@,
        Reason::CredentialMismatch => entry.1@ == "credential_mismatch"@,
        Reason::ScopeMissing => entry.1@ == "scope_missing"@,
        Reason::ResponseTooLarge => entry.1@ == "response_too_large"@,
        Reason::ResponseBody => entry.1@ == "response_body"@,
        Reason::RuntimeLedgerHold => entry.1@ == "runtime_ledger_hold"@,
        Reason::InputAuthority => entry.1@ == "input_authority"@,
        Reason::PromptNotWritten => entry.1@ == "prompt_not_written"@,
        Reason::Unknown => entry.1@ == "unknown"@,
    }
}

pub open spec fn keep_first_rule<T>(kept: Option<T>, next: T, first: T) -> bool {
    first == if kept is Some { kept->0 } else { next }
}

pub open spec fn reported_failure_rule(failure: Option<Failure>, reported: Failure) -> bool {
    match failure {
        Some(recorded) => reported == recorded,
        None => reported.dependency is Local && reported.reason is Unknown,
    }
}

pub open spec fn counter_index_rule(operation: Operation, failure: Failure, index: usize) -> bool {
    &&& index == (operation_place(operation) * 6 + dependency_place(failure.dependency)) * 25 + reason_place(failure.reason)
    &&& index < COUNTERS
}

} // verus!
