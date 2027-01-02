verus! {

pub open spec fn publication_refusal_rule(
    conflict: bool, source: RefusalSource, result: Option<PublicationFailure>,
) -> bool {
    match result {
        Some(PublicationFailure::OwnerAuthorityRefused) => conflict && source is OwnerAuthority,
        Some(PublicationFailure::WorkLeaseChanged) => conflict && source == (RefusalSource::Validation { lease_held: false }),
        Some(_) => false,
        None => !conflict || source == (RefusalSource::Validation { lease_held: true }),
    }
}

pub open spec fn write_conflict_rule(code: Option<i32>, result: bool) -> bool {
    result <==> code == Some(112i32)
}

pub open spec fn retry_waits_rule(attempt: usize, result: bool) -> bool {
    result <==> attempt != 0
}

pub open spec fn publication_reported_rule(elapsed_ms: u64, attempts: usize, result: bool) -> bool {
    result <==> elapsed_ms >= 100 || attempts >= 2
}

pub open spec fn elapsed_time_rule(milliseconds: u128, result: u64) -> bool {
    result as int == if milliseconds <= u64::MAX { milliseconds as int } else { u64::MAX as int }
}

pub open spec fn publication_failure_label_rule(failure: PublicationFailure, name: &str) -> bool {
    name@ == match failure {
        PublicationFailure::KnownAbortedCas => "known_aborted_cas"@,
        PublicationFailure::OwnerAuthorityRefused => "owner_authority_refused"@,
        PublicationFailure::WorkLeaseChanged => "work_lease_changed"@,
        PublicationFailure::UnknownCommit => "unknown_commit"@,
    }
}

}
