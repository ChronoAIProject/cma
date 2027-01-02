use cma_operation_runner::fenced_timeout::provision_capture_prefix::{
    provision_capture_claim_answer, provision_capture_legacy, provision_capture_legacy_result,
    provision_capture_prefix, CapturePrefixAction as Action, CapturePrefixObservation as Observation,
    LegacyCaptureAction as LegacyAction, LegacyCaptureObservation as LegacyObservation,
    ProvisionCaptureProvider as Provider,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_provision_capture_prefix(parent: u64, authority: u32, cleanup: u16, proved: u8, error: i64) {
    let detached = Provider::<u8, u8>::Detached(proved);
    let journal = Provider::<u8, u8>::Journal(19);
    let invalid = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(Observation::Proof(false));
    let valid = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(Observation::Proof(true));
    let parent_error = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Parent(MajorOpKind::ProvisionSandbox, Err(error), Some(&detached)),
    );
    let empty_parent = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Parent(MajorOpKind::ProvisionSandbox, Ok(None), None),
    );
    let cold = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Parent(MajorOpKind::ProvisionSandbox, Ok(Some(parent)), Some(&journal)),
    );
    let prepared = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Parent(MajorOpKind::ClaimPreparedSandbox, Ok(Some(parent)), Some(&journal)),
    );
    let prepared_detached = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Parent(MajorOpKind::ClaimPreparedSandbox, Ok(Some(parent)), Some(&detached)),
    );
    let detached_error = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Err(error), false, Some(&journal)),
    );
    let gone = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Ok(None), true, Some(&detached)),
    );
    let no_detached = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Ok(None), true, None),
    );
    let no_checkpoint = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Ok(Some((authority, None))), true, None),
    );
    let engine = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Ok(Some((authority, Some(cleanup)))), true, Some(&detached)),
    );
    let legacy = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Detached(parent, Ok(Some((authority, Some(cleanup)))), false, Some(&journal)),
    );
    let bad = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Qualified(parent, authority, cleanup, false, Some(&detached)),
    );
    let wrong_provider = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Qualified(parent, authority, cleanup, true, Some(&journal)),
    );
    let compare = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Qualified(parent, authority, cleanup, true, Some(&detached)),
    );
    let direct = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Qualified(parent, authority, cleanup, true, None),
    );
    let changed = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Compared(parent, authority, cleanup, false),
    );
    let exact = provision_capture_prefix::<u64, u32, u16, u8, u8, i64>(
        Observation::Compared(parent, authority, cleanup, true),
    );
    assert(invalid is MismatchedProof && valid is ReadParent && parent_error == Action::Refuse(error) && empty_parent is Pending && cold == Action::ReadDetached(parent) && prepared == Action::Captured(parent, None) && prepared_detached is Pending && detached_error == Action::Refuse(error) && gone is Pending && no_detached == Action::Captured(parent, None) && no_checkpoint is Pending && engine == Action::CheckEngine(parent, authority, cleanup, Some(&detached)) && legacy == Action::CheckLegacy(parent, authority, cleanup, Some(&journal)) && bad is Pending && wrong_provider is Pending && (compare matches Action::CompareDetached(p, d, c, q) && (p, d, c, *q) == (parent, authority, cleanup, proved)) && direct == Action::Captured(parent, Some((authority, cleanup))) && changed is Pending && exact == Action::Captured(parent, Some((authority, cleanup)))); // checks provision_capture_prefix_result with provision_capture_prefix_client::check_provision_capture_prefix in fenced_timeout::provision_capture_prefix::capture_reads_and_matches_original_detached_checkpoint
}

fn same_fixture_claim(left: &u64, right: &u64) -> (result: bool)
    ensures result == (*left == *right),
{
    *left == *right
}

proof fn provision_capture_legacy_has_one_answer<'a, Origin, Claim, F: FnOnce(&'a Claim, &'a Claim) -> bool>(
    observed: LegacyObservation<'a, Origin, Claim>,
    same_claim: F,
    first: LegacyAction<'a, Origin>,
    second: LegacyAction<'a, Origin>,
)
    requires
        provision_capture_claim_answer(observed, same_claim),
        provision_capture_legacy_result(observed, same_claim, first),
        provision_capture_legacy_result(observed, same_claim, second),
    ensures first == second,
{
    match observed {
        LegacyObservation::Revision(_, _) => { assert(first == second); }
        LegacyObservation::Origin(_) => { assert(first == second); }
        LegacyObservation::Claim(_, _, _) => { assert(first == second); }
        LegacyObservation::Member(_) => { assert(first == second); }
    }
}

pub fn check_provision_capture_legacy(origin: u32, revision: u64, recorded: &u64, expected: &u64) {
    let same = provision_capture_legacy::<u32, u64, _>(LegacyObservation::Revision(revision, revision), same_fixture_claim);
    let changed = provision_capture_legacy::<u32, u64, _>(LegacyObservation::Revision(5, 6), same_fixture_claim);
    let absent = provision_capture_legacy::<u32, u64, _>(LegacyObservation::Origin(None), same_fixture_claim);
    let present = provision_capture_legacy(LegacyObservation::Origin(Some(&origin)), same_fixture_claim);
    let missing_recorded = provision_capture_legacy(LegacyObservation::Claim(&origin, None, Some(expected)), same_fixture_claim);
    let missing_expected = provision_capture_legacy(LegacyObservation::Claim(&origin, Some(recorded), None), same_fixture_claim);
    let missing_both = provision_capture_legacy(LegacyObservation::Claim(&origin, None, None), same_fixture_claim);
    let claim = provision_capture_legacy(LegacyObservation::Claim(&origin, Some(recorded), Some(expected)), same_fixture_claim);
    let bad_member = provision_capture_legacy::<u32, u64, _>(LegacyObservation::Member(false), same_fixture_claim);
    let member = provision_capture_legacy::<u32, u64, _>(LegacyObservation::Member(true), same_fixture_claim);
    let ghost claim_exact = if *recorded == *expected {
        claim matches LegacyAction::CheckMember(actual) && *actual == origin
    } else {
        claim is Refused
    };
    assert(same is ReadOrigin && changed is Refused && absent is Refused && (present matches LegacyAction::CompareClaim(actual) && *actual == origin) && missing_recorded is Refused && missing_expected is Refused && missing_both is Refused && claim_exact && bad_member is Refused && member is Accepted); // checks provision_capture_legacy_result with provision_capture_prefix_client::check_provision_capture_legacy in fenced_timeout::provision_capture_prefix::legacy_capture_checks_revision_claim_and_member_in_order
}

}
