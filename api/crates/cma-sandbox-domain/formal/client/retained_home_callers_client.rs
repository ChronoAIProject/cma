use cma_sandbox_domain::home_restore_custody::SandboxHomeRestoreEvidenceKind;
use cma_sandbox_domain::retained_home_callers::*;
use cma_sandbox_domain::retained_home_validation::restore_identifier_rule;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::resource_access::digest_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn archive_receipt_follows_the_original_header(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    let canonical = "operation";
    let valid = checked_archive_receipt(RetirementArchiveHeader {
        format: 1, operation_is_nil: false, operation: canonical, canonical_operation: canonical,
        digests: [good, good, good],
    }, Some(17u8), 7u8);
    let refused = checked_archive_receipt(RetirementArchiveHeader {
        format: 1, operation_is_nil: false, operation: canonical, canonical_operation: canonical,
        digests: [good, good, bad],
    }, Some(17u8), 7u8);
    let absent = checked_archive_receipt(RetirementArchiveHeader {
        format: 1, operation_is_nil: false, operation: canonical, canonical_operation: canonical,
        digests: [good, good, good],
    }, None::<u8>, 7u8);
    assert(valid == Ok(Some(17u8)) && refused == Err(7u8) && absent == Ok(None)); // checks checked_archive_receipt_rule with retained_home_callers_client::archive_receipt_follows_the_original_header in retained_home_callers::archive_preserves_header_receipt_and_retirement_order
}

pub fn archive_phase_never_masks_original_validation() {
    let absent = checked_archive_status(SandboxStatus::Active, None, 7u8);
    let invalid = checked_archive_status(SandboxStatus::Active, Some((Err(3u8), true)), 7);
    let held = checked_archive_status(SandboxStatus::Retiring, Some((Ok(()), false)), 7u8);
    let missing = checked_archive_status(SandboxStatus::Retired, Some((Ok(()), false)), 7u8);
    let verified = checked_archive_status(SandboxStatus::Retired, Some((Ok(()), true)), 7u8);
    assert(absent == Ok(()) && invalid == Err(3u8) && held == Ok(()) && missing == Err(7u8) && verified == Ok(())); // checks checked_archive_status_rule with retained_home_callers_client::archive_phase_never_masks_original_validation in retained_home_callers::archive_preserves_header_receipt_and_retirement_order
}

pub fn restore_receipt_keeps_the_exact_replacement(identity: &str, other: &str, digest: &str)
    requires restore_identifier_rule(identity), restore_identifier_rule(other),
        identity@ != other@, digest_rule(digest.spec_bytes()),
{
    let record = RestoredHomeRecord {
        restore: identity, backup: identity, operation: identity, requester: identity, key: digest,
        requested_at: Some(1), observed_at: Some(2), observed: Some(identity), attested: Some(identity),
        evidence: SandboxHomeRestoreEvidenceKind::Present,
    };
    let accepted = checked_restore_receipt(record, Some(19u8), 7u8);
    let refused = checked_restore_receipt(RestoredHomeRecord {
        restore: identity, backup: identity, operation: identity, requester: identity, key: digest,
        requested_at: Some(1), observed_at: Some(2), observed: Some(identity), attested: Some(other),
        evidence: SandboxHomeRestoreEvidenceKind::Present,
    }, Some(19u8), 7u8);
    assert(accepted == Ok(Some(19u8)) && refused == Err(7u8)); // checks checked_restore_receipt_rule with retained_home_callers_client::restore_receipt_keeps_the_exact_replacement in retained_home_callers::restore_keeps_original_evidence_and_all_six_rosters
}

pub fn restore_rosters_follow_the_actual_header(home: &str, digest: &str)
    requires restore_identifier_rule(home), digest_rule(digest.spec_bytes()),
{
    let good = checked_restore_receipt_header(RestoreReceiptHeader {
        inventory: digest, home, generation: 1, restored_to: Some(2), completed_at: Some(3),
    }, 19u8, 7u8);
    let incomplete = checked_restore_receipt_header(RestoreReceiptHeader {
        inventory: digest, home, generation: 1, restored_to: Some(2), completed_at: None,
    }, 19u8, 7u8);
    assert(good == Ok(19u8) && incomplete == Err(7u8)); // checks checked_restore_receipt_header_rule with retained_home_callers_client::restore_rosters_follow_the_actual_header in retained_home_callers::restore_keeps_original_evidence_and_all_six_rosters
}

pub fn restore_checks_even_the_last_roster(identity: &str)
    requires restore_identifier_rule(identity),
{
    let ids = [identity];
    let duplicate = [identity, identity];
    let good = restore_receipt_rosters_valid(RestoreReceiptRosters {
        covered_agents: &ids, uncovered_agents: &[], missing_workspaces: &[],
        missing_worktrees: &[], removed_agent_homes: &[], removed_worktrees: &ids,
    });
    let last = restore_receipt_rosters_valid(RestoreReceiptRosters {
        covered_agents: &ids, uncovered_agents: &[], missing_workspaces: &[],
        missing_worktrees: &[], removed_agent_homes: &[], removed_worktrees: &duplicate,
    });
    let overlap = restore_receipt_rosters_valid(RestoreReceiptRosters {
        covered_agents: &ids, uncovered_agents: &ids, missing_workspaces: &[],
        missing_worktrees: &[], removed_agent_homes: &[], removed_worktrees: &[],
    });
    assert(good && !last && !overlap); // checks restore_receipt_rosters_rule with retained_home_callers_client::restore_checks_even_the_last_roster in retained_home_callers::restore_keeps_original_evidence_and_all_six_rosters
}

pub fn old_home_keeps_its_validation_refusal() {
    let invalid = checked_retained_pair::<(), _, _>(Err(3u8), None::<u8>, 7);
    let missing = checked_retained_pair(Ok(()), None::<u8>, 7u8);
    let original = checked_retained_pair(Ok(()), Some(19u8), 7u8);
    assert(invalid == Err(3u8) && missing == Err(7u8) && original == Ok(((), 19u8))); // checks checked_retained_pair_rule with retained_home_callers_client::old_home_keeps_its_validation_refusal in retained_home_callers::old_home_failure_precedes_its_missing_receipt
}

}
