use cma_usage::{
    self as usage,
    completeness_contract::{Basis, Coverage, Dimension},
    usage_export::EvidenceError,
    AllocatedResource, MinuteOutcome, RetainedRevision, RetryUpdate,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn check_semantic_exclusions() {
    let fields = usage::semantic_exclusions();
    assert(fields@[0]@ == "statement_id"@ && fields@[1]@ == "revision"@ && fields@[2]@ == "previous_statement_digest"@ && fields@[3]@ == "positions"@); // checks semantic_exclusions_rule as export_semantic_exclusions with check_semantic_exclusions in completeness_publication::completeness_publication_preserves_bytes_and_predecessor
}

fn check_completeness_revision(stored: i64) {
    let changed = usage::completeness_revision(Some(RetainedRevision::Changed(Some(stored))));
    assert(changed is Ok <==> -1 <= stored < i64::MAX);
    assert(changed matches Ok(Some(revision)) ==> revision as int == stored as int + 1);

    let initial = usage::completeness_revision(None);
    assert(initial == Ok(Some(1))); // checks completeness_revision_rule as export_completeness_revision with check_completeness_revision in completeness_publication::completeness_publication_preserves_bytes_and_predecessor
    let same = usage::completeness_revision(Some(RetainedRevision::Unchanged));
    assert(same == Ok(None));
    let minus_one = usage::completeness_revision(Some(RetainedRevision::Changed(Some(-1))));
    assert(minus_one == Ok(Some(0)));
    let missing = usage::completeness_revision(Some(RetainedRevision::Changed(None)));
    assert(missing == Err(EvidenceError::Corrupt));
    let overflow = usage::completeness_revision(Some(RetainedRevision::Changed(Some(i64::MAX))));
    assert(overflow == Err(EvidenceError::Corrupt));
}

fn check_completeness_size(bytes: usize) {
    let accepted = usage::completeness_size_allowed(bytes);
    assert(accepted <==> bytes <= 524_288); // checks completeness_size_rule as export_completeness_size with check_completeness_size in completeness_publication::completeness_publication_preserves_bytes_and_predecessor
    let exact = usage::completeness_size_allowed(524_288);
    let above = usage::completeness_size_allowed(524_289);
    assert(exact && !above);
}

fn check_predecessor_digest(digest: &str) {
    let bound = usage::predecessor_digest(Some(Some(digest)));
    assert(bound == Ok(Some(digest))); // checks predecessor_digest_rule as export_predecessor_digest with check_predecessor_digest in completeness_publication::completeness_publication_preserves_bytes_and_predecessor
    let first = usage::predecessor_digest(None);
    let malformed = usage::predecessor_digest(Some(None));
    let literal = usage::predecessor_digest(Some(Some("revision-one")));
    assert(first == Ok(None) && malformed == Err(EvidenceError::Corrupt));
    assert(literal == Ok(Some("revision-one")));
}

fn check_retained_text_matches(stored: Option<&str>, expected: &str) {
    let accepted = usage::retained_text_matches(stored, expected);
    assert(accepted <==> (stored matches Some(text) && text.spec_bytes() == expected.spec_bytes())); // checks retained_text_matches_rule as export_retained_text_matches with check_retained_text_matches in completeness_publication::completeness_publication_preserves_bytes_and_predecessor
    let missing = usage::retained_text_matches(None, "retained");
    let exact = usage::retained_text_matches(Some("retained"), "retained");
    assert(!missing && exact);
}

fn check_allocated_resource(running: bool, disk_gib: u32) {
    let disk = usage::allocated_resource(Dimension::Disk, running, disk_gib);
    assert((disk matches Some(AllocatedResource::Home)) <==> disk_gib > 0);
    let memory = usage::allocated_resource(Dimension::Memory, true, 0);
    assert(memory matches Some(AllocatedResource::Runtime)); // checks allocated_resource_rule as export_allocated_resource with check_allocated_resource in completeness_publication::completeness_coverage_uses_exact_fact_and_resource
    let stopped = usage::allocated_resource(Dimension::Cpu, false, 8);
    assert(stopped.is_none());
}

fn check_coverage_fields(dimension: Dimension) {
    let fields = usage::coverage_fields(dimension, Basis::Allocated);
    assert(fields.0@ == "memory"@ <==> dimension is Memory);
    let measured = usage::coverage_fields(Dimension::Disk, Basis::Measured);
    let allocated = usage::coverage_fields(Dimension::Disk, Basis::Allocated);
    assert(measured.0@ == "disk"@ && measured.1@ == "sandbox_disk_used_byte_milliseconds_v1"@ && allocated.1@ == "sandbox_disk_gib_seconds"@); // checks coverage_fields_rule as export_coverage_fields with check_coverage_fields in completeness_publication::completeness_coverage_uses_exact_fact_and_resource
}

fn check_allocated_fact_coverage(quality: &str, quantity: Option<&str>) {
    let actual = usage::allocated_fact_coverage(quality, quantity);
    assert(actual == Ok(Coverage::ObservedZero) ==> (quantity matches Some(text) && text.spec_bytes() == "0".spec_bytes()));
    let zero = usage::allocated_fact_coverage("observed", Some("0"));
    assert(zero == Ok(Coverage::ObservedZero)); // checks allocated_fact_coverage_rule as export_allocated_fact_coverage with check_allocated_fact_coverage in completeness_publication::completeness_coverage_uses_exact_fact_and_resource
    let no_quantity = usage::allocated_fact_coverage("observed", None);
    assert(no_quantity == Err(EvidenceError::Corrupt));
}

fn check_outcome_fields(reason: &'static str) {
    let pending = usage::outcome_fields(MinuteOutcome::Retry(reason));
    assert(pending.0@ == "pending"@ && pending.1 == Some(reason)); // checks outcome_fields_rule as export_outcome_fields with check_outcome_fields in completeness_publication::completeness_retry_keeps_attempt_and_basis_rules
    let staged = usage::outcome_fields(MinuteOutcome::Staged);
    let held = usage::outcome_fields(MinuteOutcome::Held("gap"));
    assert(staged.0@ == "staged"@ && staged.1.is_none());
    assert(held.0@ == "held"@ && held.1 == Some("gap"));
}

fn check_outcome_attempts(previous: i64) {
    let actual = usage::outcome_attempts(Some(previous));
    assert(actual matches Ok(count) ==> count as int == previous as int + 1); // checks outcome_attempts_rule as export_outcome_attempts with check_outcome_attempts in completeness_publication::completeness_retry_keeps_attempt_and_basis_rules
    let initial = usage::outcome_attempts(None);
    assert(initial == Ok(1));
    let overflow = usage::outcome_attempts(Some(i64::MAX));
    assert(overflow == Err(EvidenceError::Corrupt));
}

fn check_allocated_retry_delay(attempts: i64) {
    let actual = usage::allocated_retry_delay(attempts);
    assert(60 <= actual <= 3600);
    let capped = usage::allocated_retry_delay(6);
    assert(capped == 3600); // checks allocated_retry_delay_rule as export_allocated_retry_delay with check_allocated_retry_delay in completeness_publication::completeness_retry_keeps_attempt_and_basis_rules
    let first = usage::allocated_retry_delay(1);
    let negative = usage::allocated_retry_delay(i64::MIN);
    assert(first == 120 && negative == 60);
}

fn check_allocated_retry_update(attempts: i64) {
    let measured = usage::allocated_retry_update(Basis::Measured, MinuteOutcome::Retry("gap"), attempts);
    let allocated = usage::allocated_retry_update(Basis::Allocated, MinuteOutcome::Retry("gap"), 0);
    let held = usage::allocated_retry_update(Basis::Allocated, MinuteOutcome::Held("gap"), attempts);
    assert(measured is Leave && (allocated matches RetryUpdate::Schedule(60)) && held is Clear); // checks allocated_retry_update_rule as export_allocated_retry_update with check_allocated_retry_update in completeness_publication::completeness_retry_keeps_attempt_and_basis_rules
}

}
