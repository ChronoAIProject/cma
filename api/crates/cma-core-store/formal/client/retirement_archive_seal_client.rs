use cma_core_store::retirement_archive::seal_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn same_owner(left: Option<&u8>, right: Option<&u8>) -> (same: bool)
    ensures same == (left == right),
{
    match (left, right) {
        (Some(left), Some(right)) => *left == *right,
        (None, None) => true,
        _ => false,
    }
}

pub fn exact_original_owner_and_lease() {
    let same = (Some(&4u8), Some(&4u8));
    let different = (Some(&3u8), Some(&4u8));
    let numbered = archive_original_route::<u8, u8, u8>(
        Ok("sandbox"), "sandbox", same, ArchiveLeaseField::Stored(8), same_owner,
    );
    let historical = archive_original_route::<u8, u8, u8>(
        Ok("sandbox"), "sandbox", same, ArchiveLeaseField::Null, same_owner,
    );
    let missing = archive_original_route::<u8, u8, u8>(
        Ok("sandbox"), "sandbox", same, ArchiveLeaseField::Missing, same_owner,
    );
    let wrong = archive_original_route::<u8, u8, u8>(
        Ok("sandbox"), "sandbox", different, ArchiveLeaseField::Stored(8), same_owner,
    );
    let foreign = archive_original_route::<u8, u8, u8>(
        Err(6), "sandbox", same, ArchiveLeaseField::Null, same_owner,
    );
    let ghost exact = numbered == OriginalArchiveLease::Numbered(8u8)
        && historical is Historical && missing is Historical && wrong is Refused && foreign is Refused;
    assert(exact); // checks archive_original_route_result with retirement_archive_seal_client::exact_original_owner_and_lease in retirement_archive_seal::original_source_requires_its_owner_and_exact_lease_shape
}

pub proof fn archive_original_route_has_one_answer<
    'a, T, B, E, F: FnOnce(Option<&'a B>, Option<&'a B>) -> bool,
>(
    id: &Result<&str, E>, expected: &str, owner: (Option<&'a B>, Option<&'a B>),
    lease: &ArchiveLeaseField<T>, compare: F,
    left: &OriginalArchiveLease<T>, right: &OriginalArchiveLease<T>,
)
    requires
        archive_original_owner_answer(id, expected, owner, compare),
        archive_original_route_result(id, expected, owner, lease, compare, left),
        archive_original_route_result(id, expected, owner, lease, compare, right),
    ensures
        left == right,
{
}

pub fn evidence_requires_the_exact_original_text() {
    let valid = archive_evidence_text_matches::<u8>(Ok("original"), "original");
    let foreign = archive_evidence_text_matches::<u8>(Ok("other"), "original");
    let unreadable = archive_evidence_text_matches(Err(6u8), "original");
    let ghost exact = valid && !foreign && !unreadable;
    assert(exact); // checks archive_evidence_text_result with retirement_archive_seal_client::evidence_requires_the_exact_original_text in retirement_archive_seal::original_source_requires_its_owner_and_exact_lease_shape
}

pub fn historic_input_must_describe_retirement() {
    let parent = historical_archive_seal(HistoricalArchiveSeal::Parent {
        status: SandboxStatus::Retiring, revision: 8, expected: 8,
    });
    let different_revision = historical_archive_seal(HistoricalArchiveSeal::Parent {
        status: SandboxStatus::Retiring, revision: 9, expected: 8,
    });
    let exact_intent = historical_archive_seal(HistoricalArchiveSeal::Intent {
        digest: "digest", expected_digest: "digest", sandbox: "parent", expected_sandbox: "parent",
        transition: Some(SandboxStatus::Retiring),
    });
    let different_intent = historical_archive_seal(HistoricalArchiveSeal::Intent {
        digest: "digest", expected_digest: "digest", sandbox: "other", expected_sandbox: "parent",
        transition: Some(SandboxStatus::Retiring),
    });
    let different_transition = historical_archive_seal(HistoricalArchiveSeal::Intent {
        digest: "digest", expected_digest: "digest", sandbox: "parent", expected_sandbox: "parent",
        transition: Some(SandboxStatus::Retired),
    });
    let ghost exact = parent && !different_revision && exact_intent && !different_intent && !different_transition;
    assert(exact); // checks historical_archive_seal_result with retirement_archive_seal_client::historic_input_must_describe_retirement in retirement_archive_seal::historical_receipt_binds_original_retiring_parent_and_event
}

pub fn original_fence_requires_executing_and_released() {
    let allowed = archive_original_fence::<u8>(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, Ok(true));
    let rollback = archive_original_fence::<u8>(MajorOpKind::RetireSandbox, OpExecPhase::FencingRollback, 7, Ok(true));
    let pending = archive_original_fence::<u8>(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, Ok(false));
    let malformed = archive_original_fence(MajorOpKind::RetireSandbox, OpExecPhase::Executing, 7, Err(4u8));
    let ghost exact = allowed == Some(7) && rollback.is_none() && pending.is_none() && malformed.is_none();
    assert(exact); // checks archive_original_fence_result with retirement_archive_seal_client::original_fence_requires_executing_and_released in retirement_archive_seal::numbered_receipt_keeps_the_lease_and_original_fence
}

pub fn original_operation_and_fence_are_both_required() {
    let same = archive_numbered_seal(NumberedArchiveSeal::Lease {
        original: Ok::<u64, u8>(7), admitted_id: "original", current_id: "original",
    });
    let changed = archive_numbered_seal(NumberedArchiveSeal::Lease {
        original: Ok::<u64, u8>(7), admitted_id: "original", current_id: "other",
    });
    let refused = archive_numbered_seal(NumberedArchiveSeal::Lease {
        original: Err(4u8), admitted_id: "original", current_id: "original",
    });
    let aligned = archive_numbered_seal::<u8>(NumberedArchiveSeal::Fences { admitted: 4, current: 4 });
    let superseded = archive_numbered_seal::<u8>(NumberedArchiveSeal::Fences { admitted: 4, current: 6 });
    let ghost exact = same && !changed && !refused && aligned && !superseded;
    assert(exact); // checks archive_numbered_seal_result with retirement_archive_seal_client::original_operation_and_fence_are_both_required in retirement_archive_seal::numbered_receipt_keeps_the_lease_and_original_fence
}

}
