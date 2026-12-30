verus! {

use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn semantic_exclusions_rule(fields: [&str; 4]) -> bool {
    &&& fields@[0]@ == "statement_id"@
    &&& fields@[1]@ == "revision"@
    &&& fields@[2]@ == "previous_statement_digest"@
    &&& fields@[3]@ == "positions"@
}

pub open spec fn completeness_revision_rule(
    previous: Option<RetainedRevision>, result: Result<Option<u64>, EvidenceError>,
) -> bool {
    match result {
        Ok(None) => previous matches Some(RetainedRevision::Unchanged),
        Ok(Some(revision)) => match previous {
            None => revision == 1,
            Some(RetainedRevision::Changed(Some(stored))) =>
                0 <= revision <= i64::MAX && revision as int == stored as int + 1,
            _ => false,
        },
        Err(reason) => reason == EvidenceError::Corrupt && match previous {
            Some(RetainedRevision::Changed(None)) => true,
            Some(RetainedRevision::Changed(Some(stored))) => stored < -1 || stored == i64::MAX,
            _ => false,
        },
    }
}

pub open spec fn completeness_size_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 524_288
}

pub open spec fn predecessor_digest_rule(
    previous: Option<Option<&str>>, result: Result<Option<&str>, EvidenceError>,
) -> bool {
    match result {
        Ok(None) => previous.is_none(),
        Ok(Some(digest)) => previous == Some(Some(digest)),
        Err(reason) => reason == EvidenceError::Corrupt && previous == Some(None),
    }
}

pub open spec fn retained_text_matches_rule(
    stored: Option<&str>, expected: &str, result: bool,
) -> bool {
    result <==> (stored matches Some(text) && text.spec_bytes() == expected.spec_bytes())
}

pub open spec fn allocated_resource_rule(
    dimension: Dimension, running: bool, disk_gib: u32, result: Option<AllocatedResource>,
) -> bool {
    &&& ((result matches Some(AllocatedResource::Runtime)) <==>
        (running && (dimension is Cpu || dimension is Memory)))
    &&& ((result matches Some(AllocatedResource::Home)) <==> (disk_gib > 0 && dimension is Disk))
}

pub open spec fn coverage_fields_rule(
    dimension: Dimension, basis: Basis, result: (&str, &str),
) -> bool {
    &&& (result.0@ == "cpu"@ <==> dimension is Cpu)
    &&& (result.0@ == "memory"@ <==> dimension is Memory)
    &&& (result.0@ == "disk"@ <==> dimension is Disk)
    &&& result.1@ == match (dimension, basis) {
        (Dimension::Cpu, Basis::Allocated) => "sandbox_cpu_millis_seconds"@,
        (Dimension::Cpu, Basis::Measured) => "sandbox_cpu_core_nanoseconds_v1"@,
        (Dimension::Memory, Basis::Allocated) => "sandbox_memory_mib_seconds"@,
        (Dimension::Memory, Basis::Measured) => "sandbox_memory_working_set_byte_milliseconds_v1"@,
        (Dimension::Disk, Basis::Allocated) => "sandbox_disk_gib_seconds"@,
        (Dimension::Disk, Basis::Measured) => "sandbox_disk_used_byte_milliseconds_v1"@,
    }
}

pub open spec fn allocated_fact_coverage_rule(
    quality: &str, quantity: Option<&str>, result: Result<Coverage, EvidenceError>,
) -> bool {
    match result {
        Ok(Coverage::ObservedZero) => quality.spec_bytes() == "observed".spec_bytes()
            && (quantity matches Some(value) && value.spec_bytes() == "0".spec_bytes()),
        Ok(Coverage::Observed) => quality.spec_bytes() == "observed".spec_bytes()
            && (quantity matches Some(value) && value.spec_bytes() != "0".spec_bytes()),
        Ok(Coverage::Partial) => quality.spec_bytes() == "partial".spec_bytes(),
        Ok(Coverage::Missing) => quality.spec_bytes() == "missing".spec_bytes(),
        Ok(Coverage::Estimated) => quality.spec_bytes() == "estimated".spec_bytes(),
        Ok(Coverage::Unresolved) => false,
        Err(reason) => reason == EvidenceError::Corrupt
            && quality.spec_bytes() != "partial".spec_bytes()
            && quality.spec_bytes() != "missing".spec_bytes()
            && quality.spec_bytes() != "estimated".spec_bytes()
            && (quality.spec_bytes() != "observed".spec_bytes() || quantity.is_none()),
    }
}

pub open spec fn outcome_fields_rule(
    outcome: MinuteOutcome, result: (&str, Option<&str>),
) -> bool {
    &&& (result.0@ == "staged"@ <==> outcome is Staged)
    &&& (result.0@ == "pending"@ <==> outcome is Retry)
    &&& (result.0@ == "held"@ <==> outcome is Held)
    &&& result.1 == match outcome {
        MinuteOutcome::Staged => None,
        MinuteOutcome::Retry(reason) | MinuteOutcome::Held(reason) => Some(reason),
    }
}

pub open spec fn outcome_attempts_rule(previous: Option<i64>, result: Result<i64, EvidenceError>) -> bool {
    let prior = previous.unwrap_or(0);
    match result {
        Ok(attempts) => attempts as int == prior as int + 1,
        Err(reason) => reason == EvidenceError::Corrupt && prior == i64::MAX,
    }
}

pub open spec fn allocated_retry_delay_rule(attempts: i64, seconds: i64) -> bool {
    &&& 60 <= seconds <= 3600
    &&& (attempts <= 0 ==> seconds == 60)
    &&& (attempts >= 6 ==> seconds == 3600)
    &&& (1 <= attempts < 6 ==>
        seconds as int == 60 * seq![1int, 2int, 4int, 8int, 16int, 32int][attempts as int])
}

pub open spec fn allocated_retry_update_rule(
    basis: Basis, outcome: MinuteOutcome, attempts: i64, result: RetryUpdate,
) -> bool {
    match result {
        RetryUpdate::Leave => basis is Measured,
        RetryUpdate::Clear => basis is Allocated && !(outcome is Retry),
        RetryUpdate::Schedule(seconds) =>
            basis is Allocated && outcome is Retry && allocated_retry_delay_rule(attempts, seconds),
    }
}

}
