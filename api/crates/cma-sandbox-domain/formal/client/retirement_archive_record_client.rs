use cma_sandbox_domain::binding::validation::binding_digest_shape;
use cma_sandbox_domain::retirement_archive_record::{
    retirement_archive_preserved, retirement_archive_record_valid, retirement_archive_save_allowed, retirement_archive_state_allowed, retirement_archive_status_allowed,
    RetirementArchiveReceipt, RetirementArchiveRequirement,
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

pub fn check_retirement_archive_requirement(gate: &RetirementArchiveRequirement) {
    let result = retirement_archive_record_valid(gate);
    assert(result && gate.verified is Some ==> vstd::utf8::encode_utf8(gate.verified->0.verification_sha256@).len() == 64); // checks retirement_archive_requirement_rule with retirement_archive_record_client::check_retirement_archive_requirement in retirement_archive::retained_custody_requires_each_exact_digest
    assert(result ==> gate.format == 1 && vstd::utf8::encode_utf8(gate.operation_id@).len() == 36);
    let missing = RetirementArchiveRequirement {
        format: 2, operation_id: "invalid".to_owned(), plan_sha256: "a".to_owned(),
        source_sha256: "b".to_owned(), exclusion_sha256: "c".to_owned(), verified: None,
    };
    let rejected = retirement_archive_record_valid(&missing);

    assert(!rejected);
}

pub fn check_retirement_archive_status(status: SandboxStatus) {
    let outstanding = retirement_archive_status_allowed(status, Some(false));
    assert(outstanding == (status is Retiring)); // checks retirement_archive_status_rule with retirement_archive_record_client::check_retirement_archive_status in retirement_archive::retained_custody_requires_each_exact_digest
    let finished = retirement_archive_status_allowed(SandboxStatus::Retired, Some(true));
    assert(finished);
    let refused = retirement_archive_status_allowed(SandboxStatus::Active, Some(true));
    assert(!refused);
}

pub fn check_archive_preservation(
    current: &RetirementArchiveRequirement,
    next: &RetirementArchiveRequirement,
) {
    let observed = retirement_archive_preserved(Some(current), Some(next));
    assert(observed ==> current.verified is Some && next.verified is Some && current.verified->0.custody_sha256@ == next.verified->0.custody_sha256@); // checks retirement_archive_preservation_rule with retirement_archive_record_client::check_archive_preservation in retirement_archive::ordinary_save_retains_complete_archive_authority
    assert(observed ==> current.operation_id@ == next.operation_id@
        && current.source_sha256@ == next.source_sha256@
        && current.exclusion_sha256@ == next.exclusion_sha256@);
    let absent = retirement_archive_preserved(None, None);
    let held = RetirementArchiveRequirement {
        format: 1, operation_id: "op".to_owned(), plan_sha256: "plan".to_owned(),
        source_sha256: "source".to_owned(), exclusion_sha256: "exclusion".to_owned(), verified: None,
    };
    let verified = RetirementArchiveRequirement {
        format: 1, operation_id: "op".to_owned(), plan_sha256: "plan".to_owned(),
        source_sha256: "source".to_owned(), exclusion_sha256: "exclusion".to_owned(),
        verified: Some(RetirementArchiveReceipt {
            manifest_sha256: "manifest".to_owned(),
            custody_sha256: "custody".to_owned(),
            verification_sha256: "verification".to_owned(),
        }),
    };
    let holding = retirement_archive_preserved(Some(&held), Some(&held));
    let replay = retirement_archive_preserved(Some(&verified), Some(&verified));
    let creation = retirement_archive_preserved(None, Some(&verified));
    assert(absent && replay && !holding && !creation);
}

pub fn check_archive_save(current: &RetirementArchiveRequirement, next: &RetirementArchiveRequirement, status: SandboxStatus) {
    let allowed = retirement_archive_save_allowed(Some(current), Some(next), status);
    assert(allowed ==> status is Retiring || status is Retired); // checks retirement_archive_save_rule with retirement_archive_record_client::check_archive_save in retirement_archive::ordinary_save_keeps_exact_qualified_archive
    assert(allowed ==> current.verified is Some && next.verified is Some);
    let empty = retirement_archive_save_allowed(None, None, SandboxStatus::Active);
    let introduced = retirement_archive_save_allowed(None, Some(next), SandboxStatus::Retired);
    assert(empty && !introduced);
}


pub fn check_archive_state(gate: &RetirementArchiveRequirement, status: SandboxStatus) {
    let allowed = retirement_archive_state_allowed(Some(gate), status);
    assert(allowed ==> status is Retiring || (status is Retired && gate.verified is Some)); // checks retirement_archive_state_rule with retirement_archive_record_client::check_archive_state in retirement_archive::retained_archive_state_preserves_verified_status
    assert(allowed ==> gate.format == 1);
    let absent = retirement_archive_state_allowed(None, SandboxStatus::Active);
    let wrong_status = retirement_archive_state_allowed(Some(gate), SandboxStatus::Active);
    assert(absent && !wrong_status);
}

} // verus!
