use cma_core_store::create_rollback::terminal_custody::{
    recorded_cleanup_one_answer,
    recorded_cleanup_rule,
    settled_confirmation_one_answer,
    settled_confirmation_rule,
    settled_replay_one_answer,
    settled_replay_rule,
};
use cma_core_store::create_rollback::terminal_custody::{
    create_cleanup_read, create_status_projection, create_terminal_custody,
    create_terminal_predicate, recorded_cleanup, settled_confirmation, settled_create_read,
    settled_parent, settled_replay, CreateCleanupRead, CreateStatusError, SettledConfirmation,
    SettledCreateRead,
};
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {
    pub fn linked_create_terminal_custody(
        status: SandboxStatus, stored: &ActiveOpLease, expected: &ActiveOpLease,
        receipt: Option<i64>, rollback: &ActiveOpLease, other_member: &ActiveOpLease,
    )
        requires
            lease_facts(rollback).2 == 7,
            lease_facts(rollback).7 is FencingRollback,
            lease_facts(other_member).0 == lease_facts(rollback).0,
            lease_facts(other_member).1 == lease_facts(rollback).1,
            lease_facts(other_member).2 == 7,
            lease_facts(other_member).4 != lease_facts(rollback).4,
            lease_facts(other_member).7 is FencingRollback,
    {
        let actual = create_terminal_custody(status, stored, expected, receipt);
        let accepted = create_terminal_custody(SandboxStatus::Failed, rollback, rollback, Some(7));
        let foreign = create_terminal_custody(SandboxStatus::Failed, other_member, rollback, Some(7));
        let invalid = create_terminal_custody(SandboxStatus::Failed, rollback, rollback, Some(-1));
        let ghost old = lease_facts(stored);
        let ghost wanted = lease_facts(expected);
        let ghost exact = actual ==> (old.4 == wanted.4 && old.2 == wanted.2 && old.7 is FencingRollback);
        assert(exact && accepted && !foreign && !invalid); // checks create_terminal_custody_rule with create_terminal_custody_client::linked_create_terminal_custody in create_terminal_custody::confirmation_requires_the_original_custody
    }

    pub fn linked_settled_create_read(
        status: SandboxStatus, stored: Option<&ActiveOpLease>, expected: &ActiveOpLease,
        receipt: Option<i64>, executing: &ActiveOpLease, stale: &ActiveOpLease,
    )
        requires
            lease_facts(executing).2 == 7,
            lease_facts(executing).7 is Executing,
            lease_facts(stale).2 == 6,
    {
        let actual = settled_create_read(status, stored, expected, receipt);
        let missing = settled_create_read(SandboxStatus::Provisioning, None, executing, None);
        let displaced = settled_create_read(SandboxStatus::Provisioning, Some(stale), executing, None);
        let wrong_phase = settled_create_read(SandboxStatus::Failed, Some(executing), executing, Some(7));
        let cleanup = settled_create_read(SandboxStatus::Failed, Some(executing), executing, None);
        let ghost exact = match stored {
            None => actual is Superseded,
            Some(lease) => (actual is StaleFence) == (lease_facts(lease).2 != lease_facts(expected).2),
        };
        assert(exact && missing is Superseded && displaced is StaleFence && wrong_phase is WrongPhase && cleanup is CheckCleanup); // checks settled_create_read_rule with create_terminal_custody_client::linked_settled_create_read in create_terminal_custody::first_read_checks_fence_before_phase_and_cleanup
    }

    pub fn linked_create_status_projection(top: Option<&str>, record: Option<&str>) {
        let observed = create_status_projection(top, record);
        let exact = create_status_projection(Some("failed"), Some("failed"));
        let stale = create_status_projection(Some("failed"), Some("retired"));
        let missing = create_status_projection(None, None);
        let missing_record = create_status_projection(Some("failed"), None);
        proof {
            reveal_strlit("failed");
            reveal_strlit("retired");
        }
        assert(match observed {
            Ok(tag) => top == Some(tag),
            Err(_) => true,
        });
        assert(exact is Ok);
        assert(missing == Err(CreateStatusError::InvalidStatus));
        assert(missing_record == Err(CreateStatusError::InvalidRecord));
        assert(stale == Err(CreateStatusError::Disagrees)); // checks create_status_projection_rule with create_terminal_custody_client::linked_create_status_projection in create_terminal_custody::persisted_status_preserves_corruption_order
    }

    pub fn linked_create_cleanup_read(kind: MajorOpKind, present: bool, expected: Option<&u64>) {
        let observed = create_cleanup_read(kind, present, expected);
        let ghost retains_input = match observed {
            CreateCleanupRead::Prepared { cleanup, .. } => expected == Some(cleanup),
            CreateCleanupRead::Journal { cleanup, .. } => expected == Some(cleanup),
            _ => expected is None,
        };
        let missing = create_cleanup_read::<u64>(MajorOpKind::ProvisionSandbox, true, None);
        let absent = create_cleanup_read::<u64>(MajorOpKind::PauseSandbox, true, None);
        let cleanup = 7u64;
        let prepared = create_cleanup_read(MajorOpKind::ClaimPreparedSandbox, false, Some(&cleanup));
        let cold = create_cleanup_read(MajorOpKind::ProvisionSandbox, false, Some(&cleanup));
        let ghost stored_prepared = prepared matches CreateCleanupRead::Prepared { cleanup, field }
            && *cleanup == 7 && field@ == "op_prepared_claim_cleanup"@;
        let ghost stored_cold = cold matches CreateCleanupRead::Journal { cleanup, posts, claim, field, path }
            && *cleanup == 7 && posts@ == "op_create_provider_posts"@ && claim@ == "claim"@
            && field@ == "claim_cleanup"@ && path@ == "op_create_provider_posts.claim.claim_cleanup"@;
        assert(retains_input && missing is Required && absent is Absent && stored_prepared && stored_cold); // checks create_cleanup_read_rule with create_terminal_custody_client::linked_create_cleanup_read in create_terminal_custody::persisted_cleanup_selects_and_compares_the_original_record
    }

    pub fn linked_create_terminal_predicate() {
        let plan = create_terminal_predicate();
        let ghost compares_failed_rows = plan.terms@[0].0@ == "$status"@
            && plan.terms@[1].0@ == "$record.status"@
            && plan.terms@[0].1@ == "failed"@ && plan.terms@[1].1@ == "failed"@;
        let ghost compares_rollback = plan.terms@[2].0@ == "$op_lease.phase"@
            && plan.terms@[2].1@ == "fencing_rollback"@;
        assert(compares_failed_rows && compares_rollback && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@ && plan.equality@ == "$eq"@); // checks create_terminal_predicate_rule with create_terminal_custody_client::linked_create_terminal_predicate in create_terminal_custody::terminal_predicate_replaces_only_the_expression
    }

    pub fn linked_settled_parent(row: u64) {
        let present = settled_parent(Some(row));
        let gone = settled_parent(None::<u64>);
        let ghost exact = present == Ok::<u64, SettledCreateRead>(row)
            && gone == Err::<u64, SettledCreateRead>(SettledCreateRead::Superseded);
        assert(exact); // checks settled_parent_rule with create_terminal_custody_client::linked_settled_parent in create_terminal_custody::a_gone_parent_is_superseded
    }

    pub fn linked_recorded_cleanup(stored: u64, requested: u64, failure: u8) {
        let compare = |found: u64| -> (same: Result<bool, u8>)
            ensures same == Ok::<bool, u8>(found == requested),
        { Ok(found == requested) };
        let fail = |found: u64| -> (same: Result<bool, u8>)
            ensures same == Err::<bool, u8>(failure),
        { Err(failure) };
        assert(compare.ensures((stored,), Ok::<bool, u8>(stored == requested)));
        assert(fail.ensures((stored,), Err::<bool, u8>(failure)));
        let compared = recorded_cleanup(Some(stored), compare);
        let missing = recorded_cleanup(None, |found: u64| -> (same: Result<bool, u8>)
            requires false,
            ensures same == Ok::<bool, u8>(true),
        { Ok(true) });
        let unreadable = recorded_cleanup(Some(stored), fail);
        let ghost exact = missing == Ok::<Option<u64>, u8>(None) && unreadable == Err::<Option<u64>, u8>(failure)
            && compared == Ok::<Option<u64>, u8>(if stored == requested { Some(stored) } else { None });
        assert(exact); // checks recorded_cleanup_rule with create_terminal_custody_client::linked_recorded_cleanup in create_terminal_custody::a_recorded_cleanup_is_compared_only_when_present
    }

    pub fn linked_settled_confirmation(fence: u64, expected: u64, failure: u8, cleanup_failure: u8) {
        let check_custody = |held: u64| -> (same: Result<bool, u8>)
            ensures same == Ok::<bool, u8>(held == expected),
        { Ok(held == expected) };
        let clean = || -> (cleaned: Result<(), u8>)
            ensures cleaned == Ok::<(), u8>(()),
        { Ok(()) };
        let wrong_custody = |held: u64| -> (same: Result<bool, u8>)
            ensures same == Ok::<bool, u8>(false),
        { Ok(false) };
        let custody_error = |held: u64| -> (same: Result<bool, u8>)
            ensures same == Err::<bool, u8>(failure),
        { Err(failure) };
        let right_custody = |held: u64| -> (same: Result<bool, u8>)
            ensures same == Ok::<bool, u8>(true),
        { Ok(true) };
        let cleanup_error = || -> (cleaned: Result<(), u8>)
            ensures cleaned == Err::<(), u8>(cleanup_failure),
        { Err(cleanup_failure) };
        assert(check_custody.ensures((fence,), Ok::<bool, u8>(fence == expected)));
        assert(clean.ensures((), Ok::<(), u8>(())));
        assert(wrong_custody.ensures((fence,), Ok::<bool, u8>(false)));
        assert(custody_error.ensures((fence,), Err::<bool, u8>(failure)));
        assert(right_custody.ensures((fence,), Ok::<bool, u8>(true)));
        assert(cleanup_error.ensures((), Err::<(), u8>(cleanup_failure)));
        let confirmed = settled_confirmation(Some(fence), check_custody, clean);
        let without_lease = settled_confirmation(None, |held: u64| -> (same: Result<bool, u8>)
            requires false,
            ensures same == Ok::<bool, u8>(true),
        { Ok(true) }, || -> (cleaned: Result<(), u8>)
            requires false,
        { Err(cleanup_failure) });
        let custody_first = settled_confirmation(Some(fence), wrong_custody,
            || -> (cleaned: Result<(), u8>)
            requires false,
        { Err(cleanup_failure) });
        let unreadable = settled_confirmation(Some(fence), custody_error,
            || -> (cleaned: Result<(), u8>)
            requires false,
        { Ok(()) });
        let cleanup_last = settled_confirmation(Some(fence), right_custody, cleanup_error);
        let ghost exact = without_lease is WrongCustody && custody_first is WrongCustody
            && (if fence == expected { confirmed is Confirmed } else { confirmed is WrongCustody })
            && unreadable == SettledConfirmation::Failed(failure)
            && cleanup_last == SettledConfirmation::Failed(cleanup_failure);
        assert(exact); // checks settled_confirmation_rule with create_terminal_custody_client::linked_settled_confirmation in create_terminal_custody::a_confirmation_reports_custody_before_cleanup
    }

    pub fn linked_settled_replay(row: u64, failure: u8) {
        let confirm = |found: u64| -> (checked: Result<(), u8>)
            ensures checked == Ok::<(), u8>(()),
        { Ok(()) };
        let refuse = |found: u64| -> (checked: Result<(), u8>)
            ensures checked == Err::<(), u8>(failure),
        { Err(failure) };
        assert(confirm.ensures((row,), Ok::<(), u8>(())));
        assert(refuse.ensures((row,), Err::<(), u8>(failure)));
        let confirmed = settled_replay(Some(row), confirm);
        let refused = settled_replay(Some(row), refuse);
        let gone = settled_replay(None, |found: u64| -> (checked: Result<(), u8>)
            requires false,
            ensures checked == Ok::<(), u8>(()),
        { Ok(()) });
        let ghost exact = confirmed == Ok::<bool, u8>(true) && refused == Err::<bool, u8>(failure)
            && gone == Ok::<bool, u8>(false);
        assert(exact); // checks settled_replay_rule with create_terminal_custody_client::linked_settled_replay in create_terminal_custody::a_replay_needs_a_matching_row_and_its_confirmation
    }

proof fn recorded_cleanup_has_unique_result<R, E, F: FnOnce(R) -> Result<bool, E>>(
    recorded: Option<R>,
    same: F,
    one: Result<Option<R>, E>,
    other: Result<Option<R>, E>,
)
    requires
        recorded_cleanup_one_answer(recorded, same),
        recorded_cleanup_rule(recorded, same, one),
        recorded_cleanup_rule(recorded, same, other),
    ensures
        one == other,
{
}

proof fn settled_confirmation_has_unique_result<L, E, F: FnOnce(L) -> Result<bool, E>, G: FnOnce() -> Result<(), E>>(
    lease: Option<L>,
    custody: F,
    cleanup: G,
    one: SettledConfirmation<E>,
    other: SettledConfirmation<E>,
)
    requires
        settled_confirmation_one_answer(lease, custody, cleanup),
        settled_confirmation_rule(lease, custody, cleanup, one),
        settled_confirmation_rule(lease, custody, cleanup, other),
    ensures
        one == other,
{
}

proof fn settled_replay_has_unique_result<R, E, F: FnOnce(R) -> Result<(), E>>(
    matched: Option<R>,
    confirm: F,
    one: Result<bool, E>,
    other: Result<bool, E>,
)
    requires
        settled_replay_one_answer(matched, confirm),
        settled_replay_rule(matched, confirm, one),
        settled_replay_rule(matched, confirm, other),
    ensures
        one == other,
{
}

}
