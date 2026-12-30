use cma_sandbox_domain::binding::validation::binding_digest_shape;
use cma_sandbox_domain::retirement_archive_record::{
    retirement_archive_requirement_allowed, retirement_archive_status_allowed,
    valid_retirement_archive_digests,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_retirement_archive_digests(plan: &str, source: &str, exclusions: &str) {
    let observed = valid_retirement_archive_digests(plan, source, exclusions);
    let ghost expected = binding_digest_shape(plan, true)
        && binding_digest_shape(source, true) && binding_digest_shape(exclusions, true);
    assert(observed == expected); // checks retirement_archive_digests_rule with retirement_archive_record_client::check_retirement_archive_digests in retirement_archive::retained_custody_requires_each_exact_digest
}

pub fn check_retirement_archive_requirement(
    operation: &str,
    a: &str,
    b: &str,
    c: &str,
    bad_receipt: (&str, &str, &str),
) {
    let result = retirement_archive_requirement_allowed(
        1, operation, Some(operation), (a, b, c), Some(bad_receipt),
    );
    assert(result ==> binding_digest_shape(bad_receipt.2, true)); // checks retirement_archive_requirement_rule with retirement_archive_record_client::check_retirement_archive_requirement in retirement_archive::retained_custody_requires_each_exact_digest
    let wrong_version = retirement_archive_requirement_allowed(
        2, operation, Some(operation), (a, b, c), None,
    );
    assert(!wrong_version);
    let missing = retirement_archive_requirement_allowed(1, operation, None, (a, b, c), None);
    assert(!missing);
}

pub fn check_retirement_archive_status(status: SandboxStatus) {
    let outstanding = retirement_archive_status_allowed(status, Some(false));
    assert(outstanding == (status is Retiring)); // checks retirement_archive_status_rule with retirement_archive_record_client::check_retirement_archive_status in retirement_archive::retained_custody_requires_each_exact_digest
    let finished = retirement_archive_status_allowed(SandboxStatus::Retired, Some(true));
    assert(finished);
    let refused = retirement_archive_status_allowed(SandboxStatus::Active, Some(true));
    assert(!refused);
}

} // verus!
