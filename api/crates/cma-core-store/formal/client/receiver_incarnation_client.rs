use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    ReceiverRuntime, ReceiverWatermark,
};
use cma_core_store::sandbox_transactions::receiver_incarnation_rules::{
    boot_matches_reservation, bound_row_matches, confirmed_record, expected_receiver_epoch,
    field_guard, next_reserved_epoch, one_late, one_result_of, one_row_id, other_incarnation_field, receiver_owner_epoch,
    receiver_receipt, receiver_step, reservation_admitted, reserved_generation, same_receiver_leg,
    same_reserved_runtime, BoundBoot, FieldGuard, HomeEpoch, OwnerEpochRefusal, ReceiverClaim,
    ReceiverOperation, ReceiverReceipt, ReceiverStep,
};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    fn claim<'a>(fence: i64, generation: i64, predecessor: Option<i64>, reserved: Option<i64>, bound: Option<BoundBoot<'a, u8>>) -> (claim: ReceiverClaim<'a, u8>)
        ensures
            claim.operation_id@ == "revive"@ && claim.operation_fence == fence && claim.phase is Executing && claim.member@ == "member"@,
            claim.revision == 3 && claim.runtime_id@ == "runtime"@ && claim.generation == generation && claim.home_identity@ == "home"@,
            claim.predecessor_epoch == predecessor && claim.reserved_epoch == reserved && claim.bound == bound,
    {
        ReceiverClaim {
            operation_id: "revive", operation_fence: fence, phase: OpExecPhase::Executing, member: "member",
            revision: 3, runtime_id: "runtime", generation, home_identity: "home",
            predecessor_epoch: predecessor, reserved_epoch: reserved, bound,
        }
    }

    fn boot(generation: u64) -> (boot: ReceiverRuntime<'static>)
        ensures boot.sandbox_id@ == "sandbox"@ && boot.generation == generation && boot.home_identity@ == "home"@ && boot.boot_id@ == "boot"@,
    {
        ReceiverRuntime { sandbox_id: "sandbox", generation, home_identity: "home", boot_id: "boot" }
    }

    pub fn another_fence_is_another_leg() {
        let held = claim(5, 2, None, None, None);
        let same = same_receiver_leg(&held, &claim(5, 9, None, None, None));
        let later = same_receiver_leg(&held, &claim(6, 2, None, None, None));
        assert(same && !later); // checks same_receiver_leg_rule with receiver_incarnation_client::another_fence_is_another_leg in receiver_incarnation::a_leg_is_its_operation_fence_phase_and_member
    }

    pub fn another_generation_is_another_reservation() {
        let held = claim(5, 2, None, None, None);
        let same = same_reserved_runtime(&held, &claim(9, 2, Some(1), None, None));
        let next = same_reserved_runtime(&held, &claim(5, 3, None, None, None));
        assert(same && !next); // checks same_reserved_runtime_rule with receiver_incarnation_client::another_generation_is_another_reservation in receiver_incarnation::a_reservation_names_one_runtime_and_home
    }

    pub fn an_open_reservation_binds_once<E, S: Copy + FnOnce(u8) -> Result<bool, E>>(same_owner: S, Ghost(error): Ghost<E>)
        requires
            same_owner.requires((1,)), one_result_of(same_owner, 1), same_owner.ensures((1,), Ok(true)),
            same_owner.requires((2,)), one_result_of(same_owner, 2), same_owner.ensures((2,), Ok(false)),
            same_owner.requires((3,)), one_result_of(same_owner, 3), same_owner.ensures((3,), Err(error)),
    {
        let proposed = claim(5, 2, Some(7), Some(8), None);
        let unread = |owner: u8| -> (same: Result<bool, E>) requires false, { Ok(true) };
        let receiver = boot(2);
        let opened = receiver_step(Some((4u32, claim(5, 2, Some(7), Some(8), None))), &proposed, Some((9u16, &receiver)), Some(7), Some(7), unread);
        let bound = BoundBoot { owner: 1u8, epoch: 8, runtime: boot(2) };
        let replayed = receiver_step(Some((4u32, claim(5, 2, Some(7), Some(8), Some(bound)))), &proposed, Some((9u16, &receiver)), Some(7), Some(8), same_owner);
        let foreign = BoundBoot { owner: 2u8, epoch: 8, runtime: boot(2) };
        let refused = receiver_step(Some((4u32, claim(5, 2, Some(7), Some(8), Some(foreign)))), &proposed, Some((9u16, &receiver)), Some(7), Some(8), same_owner);
        let unknown = BoundBoot { owner: 3u8, epoch: 8, runtime: boot(2) };
        let failed = receiver_step(Some((4u32, claim(5, 2, Some(7), Some(8), Some(unknown)))), &proposed, Some((9u16, &receiver)), Some(7), Some(8), same_owner);
        let fresh = receiver_step(None::<(u32, ReceiverClaim<'_, u8>)>, &proposed, None::<(u16, &ReceiverRuntime<'_>)>, Some(7), Some(7), unread);
        let moved = receiver_step(None::<(u32, ReceiverClaim<'_, u8>)>, &proposed, None::<(u16, &ReceiverRuntime<'_>)>, Some(6), Some(7), unread);
        assert(opened == Ok::<ReceiverStep<u32, u16>, E>(ReceiverStep::Bind(9)) && replayed == Ok::<ReceiverStep<u32, u16>, E>(ReceiverStep::Replay(4)) && refused == Ok::<ReceiverStep<u32, u16>, E>(ReceiverStep::Superseded) && failed == Err::<ReceiverStep<u32, u16>, E>(error) && fresh == Ok::<ReceiverStep<u32, u16>, E>(ReceiverStep::Reserve) && moved == Ok::<ReceiverStep<u32, u16>, E>(ReceiverStep::Superseded)); // checks receiver_step_rule with receiver_incarnation_client::an_open_reservation_binds_once in receiver_incarnation::each_stored_record_allows_one_step
    }

    pub fn the_other_leg_uses_the_other_field() {
        let executing = other_incarnation_field(OpExecPhase::Executing);
        let rollback = other_incarnation_field(OpExecPhase::FencingRollback);
        assert(executing@ == "op_rollback_receiver_incarnation"@ && rollback@ == "op_receiver_incarnation"@); // checks other_incarnation_field_rule with receiver_incarnation_client::the_other_leg_uses_the_other_field in receiver_incarnation::the_other_leg_keeps_its_own_field
    }

    pub fn a_reservation_passes_every_epoch_of_its_home() {
        let own = HomeEpoch { home_identity: "home", highest: Some(9) };
        let foreign = HomeEpoch { home_identity: "other", highest: Some(40) };
        let next = next_reserved_epoch(Some(own), Some(foreign), "home", Some(4));
        let first = next_reserved_epoch(None, None, "home", None);
        let exhausted = next_reserved_epoch(None, None, "home", Some(i64::MAX));
        proof {
            reveal_strlit("home");
            reveal_strlit("other");
            assert("home"@.len() != "other"@.len());
            let last = seq![None::<i64>, None::<i64>, Some(i64::MAX)];
            assert(last[2] == Some(i64::MAX));
            let known = seq![Some(9i64), None::<i64>, Some(4i64)];
            assert(known[0] == Some(9i64) && known[2] == Some(4i64));
            let empty = seq![None::<i64>, None::<i64>, None::<i64>];
            assert(known != empty);
        }
        assert(next matches Ok(Some(10)) && first matches Ok(None) && exhausted is Err); // checks next_reserved_epoch_rule with receiver_incarnation_client::a_reservation_passes_every_epoch_of_its_home in receiver_incarnation::a_reservation_is_above_every_epoch_of_its_home
    }

    pub fn an_unowned_context_expects_no_epoch() {
        let absent = expected_receiver_epoch(0);
        let held = expected_receiver_epoch(5);
        let wide = expected_receiver_epoch(u64::MAX);
        assert(absent matches Ok(None) && held matches Ok(Some(5)) && wide is Err); // checks expected_receiver_epoch_rule with receiver_incarnation_client::an_unowned_context_expects_no_epoch in receiver_incarnation::a_context_without_an_owner_expects_no_epoch
    }

    pub fn only_an_image_rollback_takes_the_next_generation() {
        let revive = reserved_generation(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 4);
        let anchor = reserved_generation(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, 4);
        let refused = reserved_generation(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 4);
        let last = reserved_generation(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, u64::MAX);
        assert(revive == Some(4u64) && anchor == Some(5u64) && refused is None && last is None); // checks reserved_generation_rule with receiver_incarnation_client::only_an_image_rollback_takes_the_next_generation in receiver_incarnation::only_an_image_rollback_reserves_the_next_generation
    }

    pub fn only_the_held_operation_reserves<F: Copy + FnOnce(&str) -> bool>(
        sandbox: &OperationResource, workspace: &OperationResource, agent: &OperationResource, valid_home: F, Ghost(answer): Ghost<bool>,
    )
        requires
            *sandbox is Sandbox, *workspace is Workspace, *agent is Agent,
            forall|home: &str| #[trigger] valid_home.requires((home,)), forall|home: &str| #[trigger] one_result_of(valid_home, home),
            forall|home: &str| home@ == "home"@ ==> #[trigger] valid_home.ensures((home,), answer),
    {
        let operation = ReceiverOperation {
            resource: sandbox, operation_id: "revive", owner_member: "member", fence: 5,
            kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing, runtime_generation: 2,
        };
        proof { reveal_strlit("runtime"); }
        let own = claim(5, 2, None, None, None);
        let held = reservation_admitted(&operation, &own, valid_home);
        proof { assert(one_result_of(valid_home, own.home_identity) && valid_home.ensures((own.home_identity,), answer)); }
        let stale = reservation_admitted(&operation, &claim(4, 2, None, None, None), valid_home);
        let next = reservation_admitted(&operation, &claim(5, 3, None, None, None), valid_home);
        let of_workspace = reservation_admitted(&ReceiverOperation { resource: workspace, ..operation }, &claim(5, 2, None, None, None), valid_home);
        let of_agent = reservation_admitted(&ReceiverOperation { resource: agent, ..operation }, &claim(5, 2, None, None, None), valid_home);
        assert(held == answer && !stale && !next && !of_workspace && !of_agent); // checks reservation_admitted_rule with receiver_incarnation_client::only_the_held_operation_reserves in receiver_incarnation::a_reservation_names_the_held_operation
    }

    pub fn another_sandbox_does_not_bind() {
        proof { reveal_strlit("sandbox"); reveal_strlit("other"); assert("sandbox"@.len() != "other"@.len()); }
        let own = boot_matches_reservation("sandbox", "runtime", "sandbox", "runtime");
        let foreign = boot_matches_reservation("sandbox", "runtime", "other", "runtime");
        assert(own && !foreign); // checks boot_matches_reservation_rule with receiver_incarnation_client::another_sandbox_does_not_bind in receiver_incarnation::a_boot_of_another_sandbox_or_runtime_is_refused
    }

    pub fn an_owner_epoch_passes_the_watermark_and_the_floor<E, A: FnOnce() -> Result<ReceiverWatermark, E>, M: Copy + FnOnce() -> Result<ReceiverWatermark, E>, B: FnOnce() -> Result<ReceiverWatermark, E>>(
        present: A, missing: M, invalid: B, Ghost(error): Ghost<E>,
    )
        requires
            present.requires(()), one_late(present), present.ensures((), Ok(ReceiverWatermark::Present { retired: false, epoch: 11 })),
            missing.requires(()), one_late(missing), missing.ensures((), Ok(ReceiverWatermark::Unobserved)),
            invalid.requires(()), one_late(invalid), invalid.ensures((), Err(error)),
    {
        let unread = || -> (seen: Result<ReceiverWatermark, E>) requires false, { Ok(ReceiverWatermark::Unobserved) };
        let next = receiver_owner_epoch(&claim(5, 2, Some(7), Some(8), None), &boot(2), present);
        let floor = receiver_owner_epoch(&claim(5, 2, Some(7), Some(8), None), &boot(2), missing);
        let unknown = receiver_owner_epoch(&claim(5, 2, None, None, None), &boot(2), missing);
        let broken = receiver_owner_epoch(&claim(5, 2, None, None, None), &boot(2), invalid);
        let foreign = receiver_owner_epoch(&claim(5, 2, None, None, None), &boot(3), unread);
        assert(next == Ok::<u64, OwnerEpochRefusal<E>>(12) && floor == Ok::<u64, OwnerEpochRefusal<E>>(8) && unknown == Err::<u64, OwnerEpochRefusal<E>>(OwnerEpochRefusal::Missing) && broken == Err::<u64, OwnerEpochRefusal<E>>(OwnerEpochRefusal::Watermark(error)) && foreign == Err::<u64, OwnerEpochRefusal<E>>(OwnerEpochRefusal::OtherReceiver)); // checks owner_epoch_refusal_rule with receiver_incarnation_client::an_owner_epoch_passes_the_watermark_and_the_floor in receiver_incarnation::a_verified_boot_gets_the_next_owner_epoch
    }

    pub fn a_reservation_leaves_the_predecessor() {
        let bound = receiver_receipt(Some(3u8), Some(7));
        let reserved = receiver_receipt(None::<u8>, Some(7));
        assert(bound == ReceiverReceipt::Bound(3u8) && reserved == ReceiverReceipt::<u8>::Reserved(Some(7))); // checks receiver_receipt_rule with receiver_incarnation_client::a_reservation_leaves_the_predecessor in receiver_incarnation::a_written_record_is_read_back_with_its_owner
    }

    pub fn a_binding_belongs_to_its_own_row<'a, E, R: Copy + FnOnce() -> Result<&'a str, E>, B: FnOnce() -> Result<&'a str, E>>(
        sandbox: &'a str, other: &str, row_id: R, broken_row: B, Ghost(error): Ghost<E>,
    )
        requires
            sandbox@ != other@,
            row_id.requires(()), one_row_id(row_id), row_id.ensures((), Ok(sandbox)),
            broken_row.requires(()), one_row_id(broken_row), broken_row.ensures((), Err(error)),
    {
        let unread = || -> (id: Result<&'a str, E>) requires false, { Ok(sandbox) };
        let own = bound_row_matches(Some(sandbox), row_id);
        let foreign = bound_row_matches(Some(other), row_id);
        let broken = bound_row_matches(Some(sandbox), broken_row);
        let unbound = bound_row_matches(None, unread);
        assert(own == Ok::<bool, E>(true) && foreign == Ok::<bool, E>(false) && broken == Err::<bool, E>(error) && unbound == Ok::<bool, E>(false)); // checks bound_row_matches_rule with receiver_incarnation_client::a_binding_belongs_to_its_own_row in receiver_incarnation::a_binding_of_another_row_is_refused
    }

    pub fn a_refused_write_leaves_no_record() {
        let applied = confirmed_record(Confirmed::Applied(4u8));
        let replayed = confirmed_record(Confirmed::Replayed(4u8));
        let stale = confirmed_record(Confirmed::<u8>::StaleFence);
        let superseded = confirmed_record(Confirmed::<u8>::Superseded);
        assert(applied == Some(4u8) && replayed == Some(4u8) && stale is None && superseded is None); // checks confirmed_record_rule with receiver_incarnation_client::a_refused_write_leaves_no_record in receiver_incarnation::only_a_confirmed_write_returns_its_record
    }

    pub fn a_missing_field_must_stay_missing() {
        let stored = field_guard(Some(4u8));
        let missing = field_guard(None::<u8>);
        assert(stored == FieldGuard::Exact(4u8) && missing is Absent); // checks field_guard_rule with receiver_incarnation_client::a_missing_field_must_stay_missing in receiver_incarnation::every_guarded_field_keeps_its_stored_value
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::receiver_incarnation_rules::*;

    /// The same inputs have one answer.
    proof fn receiver_step_has_one_answer<R, B, O, E, Call5: FnOnce(O) -> Result<bool, E>>(
        held: Option<(R, ReceiverClaim<'_, O>)>, proposed: &ReceiverClaim<'_, O>, boot: Option<(B, &ReceiverRuntime<'_>)>, expected: Option<i64>, current: Option<i64>, same_owner: Call5, one: Result<ReceiverStep<R, B>, E>, other: Result<ReceiverStep<R, B>, E>,
    )
        requires
            held matches Some(held) ==> held.1.bound matches Some(bound) ==> same_owner.requires((bound.owner,)) && one_result_of(same_owner, bound.owner),
            receiver_step_rule(held, proposed, boot, expected, current, same_owner, one),
            receiver_step_rule(held, proposed, boot, expected, current, same_owner, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn reservation_admitted_has_one_answer<O, Call2: FnOnce(&str) -> bool>(
        operation: &ReceiverOperation<'_>, proposed: &ReceiverClaim<'_, O>, valid_home: Call2, one: bool, other: bool,
    )
        requires
            valid_home.requires((proposed.home_identity,)), one_result_of(valid_home, proposed.home_identity),
            reservation_admitted_rule(operation, proposed, valid_home, one),
            reservation_admitted_rule(operation, proposed, valid_home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn receiver_owner_epoch_has_one_answer<O, E, Call2: FnOnce() -> Result<ReceiverWatermark, E>>(
        reserved: &ReceiverClaim<'_, O>, boot: &ReceiverRuntime<'_>, observe: Call2, one: Result<u64, OwnerEpochRefusal<E>>, other: Result<u64, OwnerEpochRefusal<E>>,
    )
        requires
            reserved.generation as int == boot.generation as int && reserved.home_identity@ == boot.home_identity@
            ==> observe.requires(()) && one_late(observe),
            owner_epoch_refusal_rule(reserved, boot, observe, one),
            owner_epoch_refusal_rule(reserved, boot, observe, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn bound_row_matches_has_one_answer<'a, E, Call1: FnOnce() -> Result<&'a str, E>>(
        bound: Option<&str>, row_id: Call1, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            bound is Some ==> row_id.requires(()) && one_row_id(row_id),
            bound_row_matches_rule(bound, row_id, one),
            bound_row_matches_rule(bound, row_id, other),
        ensures
            one == other,
    {
    }
}
