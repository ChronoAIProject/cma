use cma::approval_consent_policy::observes_provider_consent;
use cma::consent_chain::{
    can_be_leaf, chain_covers, consent_row_allows, eligible_consent_leaf, parent_in_range,
    read_consent_chain, unique_leaf, valid_parent_indices,
    select_consent_leaf, ConsentRowCheck,
};
use cma::custody_policy::{
    custody_abort, custody_commit, custody_readback, custody_stage, AbortStep, CommitStep,
    StageFailure, StageStep,
};
use cma::expiry_policy::{
    count_expiry_settlement, expiry_receipt_allows, expiry_stage_allows, reset_expiry_cursor,
    scan_expiry_page, ExpiryReceiptCheck, ExpiryStageCheck,
};
use cma::resource_access::CredentialSource;
use cma::transactions::CommitResolution;
use cma::OutboxStatus;
use vstd::prelude::*;

verus! {

fn provider_consent_only_for_independent_credentials() {
    let bounded = observes_provider_consent(CredentialSource::Independent { expires_at: Some(5u64) });
    let unbounded = observes_provider_consent(CredentialSource::<u64>::Independent { expires_at: None });
    let retained = observes_provider_consent(CredentialSource::<u64>::Retained);
    let delegated = observes_provider_consent(CredentialSource::<u64>::Delegated { grant_digest: [0u8; 32] });
    let binding = observes_provider_consent(CredentialSource::<u64>::Binding);
    let proxy = observes_provider_consent(CredentialSource::<u64>::IdentityProxy { grant_digest: [0u8; 32] });
    let read = observes_provider_consent(CredentialSource::RequestBoundRead { expires_at: 5u64 });
    assert(bounded && unbounded && !retained && !delegated && !binding && !proxy && !read); // checks approval_observes_provider with provider_consent_only_for_independent_credentials in approval_consent_keeps_credential_sources_distinct
}

fn zero_floor_never_reads_consent() {
    let absent = read_consent_chain(0);
    let first = read_consent_chain(1);
    let high = read_consent_chain(u64::MAX);
    assert(!absent && first && high); // checks consent_floor_readable with zero_floor_never_reads_consent in consent_history_is_one_exact_chain
}

fn foreign_or_repeated_rows_do_not_qualify() {
    let foreign = consent_row_allows(ConsentRowCheck::Custody { same_owner: false, same_sandbox: true });
    let exact = consent_row_allows(ConsentRowCheck::Scope { same_services: true, stored_floor: Some(7), current_floor: 7 });
    let other = consent_row_allows(ConsentRowCheck::Scope { same_services: true, stored_floor: Some(8), current_floor: 7 });
    let missing = consent_row_allows(ConsentRowCheck::Scope { same_services: true, stored_floor: None, current_floor: 7 });
    let fork = consent_row_allows(ConsentRowCheck::Links { repeated_parent: true, duplicate_id: false });
    let repeated = consent_row_allows(ConsentRowCheck::Links { repeated_parent: false, duplicate_id: true });
    assert(!foreign && exact && !other && !missing && !fork && !repeated); // checks consent_row_exact with foreign_or_repeated_rows_do_not_qualify in consent_history_is_one_exact_chain
}

fn one_leaf_must_reach_every_row(
    empty: &[Option<usize>],
    chain: &[Option<usize>],
    disconnected: &[Option<usize>],
    missing: &[Option<usize>],
    fork: &[Option<usize>],
)
    requires
        empty@ == seq![],
        chain@ == seq![Some(2usize), None, Some(1usize)],
        disconnected@ == seq![None, Some(2usize), Some(1usize)],
        missing@ == seq![Some(1usize)],
        fork@ == seq![None, Some(0usize), Some(0usize)],
{
    let absent = select_consent_leaf(empty);
    let current = select_consent_leaf(chain);
    let cycle = select_consent_leaf(disconnected);
    let dangling = select_consent_leaf(missing);
    let two = select_consent_leaf(fork);
    assert(!parent_in_range(missing@, 0));
    assert(can_be_leaf(fork@, 1) && can_be_leaf(fork@, 2));
    assert(can_be_leaf(disconnected@, 0));
    assert(!chain_covers(disconnected@, 0, 3));
    assert forall |i: int| #[trigger] can_be_leaf(chain@, i) implies i == 0 by {
        if i == 1 {
            assert(chain@[2] == Some(1usize));
        } else if i == 2 {
            assert(chain@[0] == Some(2usize));
        }
    }
    assert forall |i: int| #[trigger] can_be_leaf(disconnected@, i) implies i == 0 by {
        if i == 1 {
            assert(disconnected@[2] == Some(1usize));
        } else if i == 2 {
            assert(disconnected@[1] == Some(2usize));
        }
    }
    assert(can_be_leaf(chain@, 0)) by {
        assert forall |i: int| 0 <= i < 3 implies #[trigger] chain@[i] != Some(0usize) by {}
    }
    assert(valid_parent_indices(chain@)) by {
        assert forall |i: int| 0 <= i < 3 implies #[trigger] parent_in_range(chain@, i) by {}
    }
    assert(unique_leaf(chain@, 0));
    assert(chain_covers(chain@, 0, 3)) by { reveal_with_fuel(chain_covers, 4); }
    assert(eligible_consent_leaf(chain@, 0));
    proof {
        assert(current is Ok) by {
            if current is Err {
                assert(exists |i: int| #[trigger] eligible_consent_leaf(chain@, i));
            }
        }
        assert(current == Ok(Some(0usize))) by {
            assert(can_be_leaf(chain@, current->Ok_0->Some_0 as int));
        }
        assert forall |leaf: int| #[trigger] eligible_consent_leaf(disconnected@, leaf)
            implies false by {
            assert(can_be_leaf(disconnected@, leaf));
            assert(leaf == 0);
        }
    }
    assert(absent == Ok(None) && current == Ok(Some(0usize)) && dangling is Err && two is Err);
    assert(cycle is Err); // checks consent_leaf_selection with one_leaf_must_reach_every_row in consent_history_is_one_exact_chain
}

fn only_completed_staging_can_commit() {
    let staged = custody_stage::<u8>(Ok(true));
    let unchanged = custody_stage::<u8>(Ok(false));
    let failed = custody_stage(Err(19u8));
    assert(staged is Commit && unchanged == StageStep::Abort(None) && failed == StageStep::Abort(Some(19u8))); // checks custody_stage_result with only_completed_staging_can_commit in custody_attempt_keeps_error_and_readback_disposition
}

fn aborted_staging_preserves_nonretryable_failures() {
    let missing = custody_abort::<u8>(None, true);
    let superseded = custody_abort::<u8>(Some(StageFailure::Superseded), true);
    let retry = custody_abort(Some(StageFailure::Retryable(19u8)), true);
    let last = custody_abort(Some(StageFailure::Retryable(19u8)), false);
    let fatal = custody_abort(Some(StageFailure::Failed(23u8)), true);
    assert(missing is Superseded && superseded is Superseded && retry is Retry && last == AbortStep::Failed(19u8) && fatal == AbortStep::Failed(23u8)); // checks custody_abort_result with aborted_staging_preserves_nonretryable_failures in custody_attempt_keeps_error_and_readback_disposition
}

fn only_unknown_commit_reads_back() {
    let committed = custody_commit::<u8>(CommitResolution::Committed, false);
    let retry = custody_commit(CommitResolution::Retry(7u8), true);
    let last = custody_commit(CommitResolution::Retry(7u8), false);
    let unknown = custody_commit(CommitResolution::Unknown(9u8), true);
    let failed = custody_commit(CommitResolution::Failed(5u8), true);
    assert(committed is Applied && retry is Retry && last == CommitStep::Failed(7u8) && unknown == CommitStep::Readback(9u8) && failed == CommitStep::Failed(5u8)); // checks custody_commit_result with only_unknown_commit_reads_back in custody_attempt_keeps_error_and_readback_disposition
}

fn missing_exact_receipt_keeps_original_commit_error() {
    let found = custody_readback(true, 9u8);
    let missing = custody_readback(false, 9u8);
    assert(found == Ok(()) && missing == Err(9u8)); // checks custody_readback_result with missing_exact_receipt_keeps_original_commit_error in custody_attempt_keeps_error_and_readback_disposition
}

fn scan_requires_buckets_and_limit() {
    let no_buckets = scan_expiry_page(0, 1);
    let zero = scan_expiry_page(1, 0);
    let one = scan_expiry_page(1, 1);
    assert(!no_buckets && !zero && one); // checks expiry_page_enabled with scan_requires_buckets_and_limit in expiry_scan_respects_page_and_settlement_boundaries
}

fn full_page_keeps_cursor() {
    let short = reset_expiry_cursor(2, 3);
    let full = reset_expiry_cursor(3, 3);
    assert(short && !full); // checks expiry_scan_wraps with full_page_keeps_cursor in expiry_scan_respects_page_and_settlement_boundaries
}

fn only_applied_settled_is_counted() {
    let superseded = count_expiry_settlement(None);
    let pending = count_expiry_settlement(Some(OutboxStatus::Pending));
    let guarded = count_expiry_settlement(Some(OutboxStatus::GuardPending));
    let dead = count_expiry_settlement(Some(OutboxStatus::DeadLetter));
    let settled = count_expiry_settlement(Some(OutboxStatus::Settled));
    assert(!superseded && !pending && !guarded && !dead && settled); // checks expiry_settlement_counted with only_applied_settled_is_counted in expiry_scan_respects_page_and_settlement_boundaries
}

fn each_stage_requires_current_shard_or_one_exact_match() {
    let current = expiry_stage_allows(ExpiryStageCheck::CurrentShard(true));
    let lost = expiry_stage_allows(ExpiryStageCheck::CurrentShard(false));
    let no_match = expiry_stage_allows(ExpiryStageCheck::ExactWrite(0));
    let one = expiry_stage_allows(ExpiryStageCheck::ExactWrite(1));
    let two = expiry_stage_allows(ExpiryStageCheck::ExactWrite(2));
    assert(current && !lost && !no_match && one && !two); // checks expiry_stage_gate with each_stage_requires_current_shard_or_one_exact_match in expiry_scan_respects_page_and_settlement_boundaries
}

fn receipt_requires_parked_credential_exact_hold_and_custody() {
    let eligible = expiry_receipt_allows(ExpiryReceiptCheck::Debt { credential: true, parked: true });
    let wrong_kind = expiry_receipt_allows(ExpiryReceiptCheck::Debt { credential: false, parked: true });
    let active = expiry_receipt_allows(ExpiryReceiptCheck::Debt { credential: true, parked: false });
    let correct = expiry_receipt_allows(ExpiryReceiptCheck::Hold { fields: 2, reauthorization: true, time_present: true });
    let extra = expiry_receipt_allows(ExpiryReceiptCheck::Hold { fields: 3, reauthorization: true, time_present: true });
    let wrong_reason = expiry_receipt_allows(ExpiryReceiptCheck::Hold { fields: 2, reauthorization: false, time_present: true });
    let no_time = expiry_receipt_allows(ExpiryReceiptCheck::Hold { fields: 2, reauthorization: true, time_present: false });
    let sealed = expiry_receipt_allows(ExpiryReceiptCheck::SealedParent(true));
    let unsealed = expiry_receipt_allows(ExpiryReceiptCheck::SealedParent(false));
    let absent = expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(None));
    let linked = expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(Some(true)));
    let mismatch = expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(Some(false)));
    assert(eligible && !wrong_kind && !active && correct && !extra && !wrong_reason && !no_time && sealed && !unsealed && absent && linked && !mismatch); // checks expiry_receipt_gate with receipt_requires_parked_credential_exact_hold_and_custody in expiry_receipt_refuses_wrong_debt_and_custody
}

}
