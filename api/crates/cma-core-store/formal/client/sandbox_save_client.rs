use cma_core_store::sandbox_transactions::operator_retirement_rules::CredentialOwner;
use cma_core_store::sandbox_transactions::sandbox_save_rules::{
    missing_row, one_comparison, one_text, release_to_fence, repair_admitted, repair_follows, repair_guard, repaired_launch, revision_follows,
    row_is_expected, save_failure, staged_revive, MissingRow, RepairClaim, RepairGuard, SaveFailure, SavedRow,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn only_the_next_revision_is_saved(expected: u64) requires expected < u64::MAX {
        let next = revision_follows(expected, expected + 1);
        let same = revision_follows(expected, expected);
        let wrapped = revision_follows(u64::MAX, 0);
        let last = revision_follows(u64::MAX, u64::MAX);
        assert(next && !same && !wrapped && !last); // checks revision_follows_rule with sandbox_save_client::only_the_next_revision_is_saved in sandbox_save::a_save_stores_the_next_revision_only
    }

    pub fn only_an_absent_row_is_not_found() {
        let (other, absent) = (missing_row(true), missing_row(false));
        assert(other is OtherSchema && absent is Absent); // checks missing_row_rule with sandbox_save_client::only_an_absent_row_is_not_found in sandbox_save::a_row_of_another_schema_is_a_conflict
    }

    pub fn a_save_keeps_both_origins<I, M, O: Copy + FnOnce(&I, &I) -> bool, F: Copy + FnOnce(&M, &M) -> bool>(
        origin: &I, moved: &I, machine: &M, changed: &M, same_origin: O, same_machine: F,
    )
        requires
            same_origin.requires((origin, origin)), one_comparison(same_origin, origin, origin), same_origin.ensures((origin, origin), true),
            same_origin.requires((origin, moved)), one_comparison(same_origin, origin, moved), same_origin.ensures((origin, moved), false),
            same_machine.requires((machine, machine)), one_comparison(same_machine, machine, machine), same_machine.ensures((machine, machine), true),
            same_machine.requires((machine, changed)), one_comparison(same_machine, machine, changed), same_machine.ensures((machine, changed), false),
    {
        let unread_origin = |a: &I, b: &I| -> (same: bool) requires false, { true };
        let unread_machine = |a: &M, b: &M| -> (same: bool) requires false, { true };
        let row = SavedRow { revision: 6, image_origin: origin, machine_image: machine };
        let next = SavedRow { revision: 7, image_origin: origin, machine_image: machine };
        let own = row_is_expected(&row, &next, 6, same_origin, same_machine);
        let stale = row_is_expected(&row, &next, 5, unread_origin, unread_machine);
        let imaged = row_is_expected(&row, &SavedRow { revision: 7, image_origin: moved, machine_image: machine }, 6, same_origin, same_machine);
        let machined = row_is_expected(&row, &SavedRow { revision: 7, image_origin: origin, machine_image: changed }, 6, same_origin, same_machine);
        assert(own && !stale && !imaged && !machined); // checks row_is_expected_rule with sandbox_save_client::a_save_keeps_both_origins in sandbox_save::a_save_keeps_both_origins
    }

    pub fn a_changed_request_needs_its_release<C, Q: Copy, R: Copy, L: Copy, F: Copy + FnOnce(Q, Q) -> bool>(
        command: C, current: Q, changed: Q, same: F, release: R, lane: L,
    )
        requires
            same.requires((current, current)), one_comparison(same, current, current), same.ensures((current, current), true),
            same.requires((current, changed)), one_comparison(same, current, changed), same.ensures((current, changed), false),
    {
        let unread = |a: Q, b: Q| -> (same: bool) requires false, { false };
        let own = release_to_fence(None::<C>, current, changed, same, Some(release), Some(lane));
        let unchanged = release_to_fence(None::<C>, current, current, same, Some(release), Some(lane));
        let unmanaged = release_to_fence(None::<C>, current, changed, same, Some(release), None::<L>);
        let unreleased = release_to_fence(None::<C>, current, changed, same, None::<R>, Some(lane));
        let revived = release_to_fence(Some(command), current, changed, unread, Some(release), Some(lane));
        assert(own == Some((release, lane)) && unchanged is None && unmanaged is None && unreleased is None && revived is None); // checks release_to_fence_rule with sandbox_save_client::a_changed_request_needs_its_release in sandbox_save::a_changed_update_request_is_fenced
    }

    pub fn a_command_revives_only_a_paused_sandbox<C: Copy>(command: C) {
        let own = staged_revive(Some(command), SandboxStatus::Paused, SandboxStatus::Reviving);
        let unproved = staged_revive(None::<C>, SandboxStatus::Paused, SandboxStatus::Reviving);
        let running = staged_revive(Some(command), SandboxStatus::Active, SandboxStatus::Reviving);
        let resting = staged_revive(Some(command), SandboxStatus::Paused, SandboxStatus::Paused);
        assert(own == Some(command) && unproved is None && running is None && resting is None); // checks staged_revive_rule with sandbox_save_client::a_command_revives_only_a_paused_sandbox in sandbox_save::only_a_paused_sandbox_is_revived_by_a_command
    }

    pub fn only_a_failed_launch_is_repaired(launch: &str) {
        let own = repaired_launch(SandboxStatus::Failed, SandboxStatus::Provisioning, Some(launch));
        let other = repaired_launch(SandboxStatus::Failed, SandboxStatus::Provisioning, None);
        let first = repaired_launch(SandboxStatus::Provisioning, SandboxStatus::Provisioning, Some(launch));
        let retired = repaired_launch(SandboxStatus::Failed, SandboxStatus::Retiring, Some(launch));
        assert(own == Some(launch) && other is None && first is None && retired is None); // checks repaired_launch_rule with sandbox_save_client::only_a_failed_launch_is_repaired in sandbox_save::only_a_failed_launch_is_repaired
    }

    pub fn a_repair_names_its_member_and_operation<E, F: Copy + FnOnce() -> Result<String, E>, B: FnOnce() -> Result<String, E>>(
        member: &str, stranger: &str, operation: &str, other: &str, routed: F, unrouted: B, Ghost(owner): Ghost<String>, Ghost(error): Ghost<E>,
    )
        requires
            owner@ == member@, stranger@ != member@, other@ != operation@,
            routed.requires(()), one_text(routed), routed.ensures((), Ok(owner)),
            unrouted.requires(()), one_text(unrouted), unrouted.ensures((), Err(error)),
    {
        let unread = || -> (member: Result<String, E>) requires false, { Ok(String::new()) };
        let claim = RepairClaim { change: Some((SandboxStatus::Failed, SandboxStatus::Provisioning)), owner_member: member, operation_id: operation, derived_operation_id: operation };
        let own = repair_admitted(claim, routed);
        let foreign = repair_admitted(RepairClaim { owner_member: stranger, ..claim }, routed);
        let underived = repair_admitted(RepairClaim { operation_id: other, ..claim }, routed);
        let failed = repair_admitted(claim, unrouted);
        let silent = repair_admitted(RepairClaim { change: None, ..claim }, unread);
        let started = repair_admitted(RepairClaim { change: Some((SandboxStatus::Failed, SandboxStatus::Retiring)), ..claim }, unread);
        assert(own == Ok::<bool, E>(true) && foreign == Ok::<bool, E>(false) && underived == Ok::<bool, E>(false) && failed == Err::<bool, E>(error) && silent == Ok::<bool, E>(false) && started == Ok::<bool, E>(false)); // checks repair_admitted_rule with sandbox_save_client::a_repair_names_its_member_and_operation in sandbox_save::a_repair_belongs_to_its_member_and_operation
    }

    pub fn a_repair_changes_nothing_else<S, F: Copy + FnOnce(&S, &S) -> bool>(repaired: &S, next: &S, changed: &S, same: F)
        requires
            same.requires((repaired, next)), one_comparison(same, repaired, next), same.ensures((repaired, next), true),
            same.requires((repaired, changed)), one_comparison(same, repaired, changed), same.ensures((repaired, changed), false),
    {
        let unread = |a: &S, b: &S| -> (same: bool) requires false, { true };
        let own = repair_follows(Some(repaired), next, same);
        let edited = repair_follows(Some(repaired), changed, same);
        let refused = repair_follows(None, next, unread);
        assert(own && !edited && !refused); // checks repair_follows_rule with sandbox_save_client::a_repair_changes_nothing_else in sandbox_save::a_repair_changes_nothing_else
    }

    pub fn only_a_taken_key_is_a_duplicate() {
        let (taken, other) = (save_failure(true), save_failure(false));
        assert(taken is Duplicate && other is Driver); // checks save_failure_rule with sandbox_save_client::only_a_taken_key_is_a_duplicate in sandbox_save::a_taken_key_is_a_duplicate
    }

    pub fn only_a_managed_credential_is_guarded<L: Copy>(lease: L) {
        let held = Some((lease, 5_100i64));
        let managed = repair_guard(CredentialOwner::Managed, held, 5_000);
        let connected = repair_guard(CredentialOwner::ManagedConnection, held, 5_000);
        let provided = repair_guard(CredentialOwner::Provided, held, 5_000);
        let bound = repair_guard::<L>(CredentialOwner::Binding, None, 5_000);
        let released = repair_guard::<L>(CredentialOwner::Managed, None, 5_000);
        let early = repair_guard(CredentialOwner::Managed, Some((lease, i64::MIN)), 1);
        assert(managed == (RepairGuard::Placed { lease, admitted_at_ms: 100 }) && connected == managed && provided is NotIssued && bound is NotIssued && released is Refused && early is Refused); // checks repair_guard_rule with sandbox_save_client::only_a_managed_credential_is_guarded in sandbox_save::only_a_managed_credential_is_guarded
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::sandbox_save_rules::*;

    /// The same inputs have one answer.
    proof fn row_is_expected_has_one_answer<I, M, Call3: FnOnce(&I, &I) -> bool, Call4: FnOnce(&M, &M) -> bool>(
        current: &SavedRow<'_, I, M>, next: &SavedRow<'_, I, M>, expected_revision: u64, same_origin: Call3, same_machine: Call4, one: bool, other: bool,
    )
        requires
            current.revision == expected_revision ==> same_origin.requires((current.image_origin, next.image_origin))
                && one_comparison(same_origin, current.image_origin, next.image_origin)
                && same_machine.requires((current.machine_image, next.machine_image))
                && one_comparison(same_machine, current.machine_image, next.machine_image),
            row_is_expected_rule(current, next, expected_revision, same_origin, same_machine, one),
            row_is_expected_rule(current, next, expected_revision, same_origin, same_machine, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn release_to_fence_has_one_answer<C, Q, R, L, Call3: FnOnce(Q, Q) -> bool>(
        command: Option<C>, current: Q, next: Q, same: Call3, release: Option<R>, lane: Option<L>, one: Option<(R, L)>, other: Option<(R, L)>,
    )
        requires
            command is None ==> same.requires((current, next)) && one_comparison(same, current, next),
            release_to_fence_rule(command, current, next, same, release, lane, one),
            release_to_fence_rule(command, current, next, same, release, lane, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn repair_admitted_has_one_answer<E, Call1: FnOnce() -> Result<String, E>>(
        claim: RepairClaim<'_>, member: Call1, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            claim.change == Some((SandboxStatus::Failed, SandboxStatus::Provisioning)) ==> member.requires(()) && one_text(member),
            repair_admitted_rule(claim, member, one),
            repair_admitted_rule(claim, member, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn repair_follows_has_one_answer<S, Call2: FnOnce(&S, &S) -> bool>(
        repaired: Option<&S>, next: &S, same: Call2, one: bool, other: bool,
    )
        requires
            repaired matches Some(repaired) ==> same.requires((repaired, next)) && one_comparison(same, repaired, next),
            repair_follows_rule(repaired, next, same, one),
            repair_follows_rule(repaired, next, same, other),
        ensures
            one == other,
    {
    }
}
