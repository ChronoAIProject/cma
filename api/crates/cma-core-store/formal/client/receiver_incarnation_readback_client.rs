use cma_sandbox_domain::lease::LeaseObservation;
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    receiver_bound_sandbox, receiver_durable_epoch, receiver_next_owner_epoch, receiver_owner_read_plan,
    ReceiverOwnerIdentity, ReceiverWatermark, ReceiverWatermarkRefusal,
};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    incarnation_field, match_decoded_receiver, read_receiver_if_authorized, read_receiver_reservation_pair, receiver_binding_matches, receiver_owner_epoch_matches,
    receiver_refresh_action, receiver_refresh_claim_action, receiver_refresh_lease, receiver_refresh_required, refresh_lease,
    receiver_reservation_epoch, receiver_reservation_fields, ReceiverBound, ReceiverExpected,
    ReceiverRefreshAction, ReceiverRefreshLease, ReceiverRefreshLeaseMatch, ReceiverRuntime,
};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    receiver_owner_epoch_from_field, receiver_record_highest_epoch, receiver_reservation_is_valid, receiver_row_matches_reservation, ReceiverOwnerEpochField,
    ReceiverReservation,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    authorized_receiver_read_answer,
    decoded_receiver_match_rule,
    decoded_receiver_validation_answer,
    receiver_authorized_read_rule,
    receiver_input_answers_once, receiver_read_answers_once,
    receiver_refresh_claim_answers,
    receiver_refresh_claim_rule,
    receiver_reservation_pair_rule,
    receiver_reservation_rollback_answer,
};
use vstd::prelude::*;

verus! {

    proof fn disclose_receiver_read<T, R: FnOnce() -> T>(read: R, answer: T)
        requires
            read.requires(()),
            read.ensures((), answer),
            forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
        ensures receiver_read_answers_once(read),
    {
        assert forall |first: T, second: T|
            #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
            implies first == second by {}
    }

    proof fn disclose_receiver_input<I, T, R: FnOnce(I) -> T>(read: R, input: I, answer: T)
        requires
            read.requires((input,)),
            read.ensures((input,), answer),
            forall |other: T| #[trigger] read.ensures((input,), other) ==> other == answer,
        ensures receiver_input_answers_once(read, input),
    {
        assert forall |first: T, second: T|
            #[trigger] read.ensures((input,), first) && #[trigger] read.ensures((input,), second)
            implies first == second by {}
    }

    pub fn linked_incarnation_field(phase: OpExecPhase) {
        let actual = incarnation_field(phase);
        let executing = incarnation_field(OpExecPhase::Executing);
        let rollback = incarnation_field(OpExecPhase::FencingRollback);
        let ghost expected = if phase is Executing { "op_receiver_incarnation"@ } else { "op_rollback_receiver_incarnation"@ };
        assert(actual@ == expected && executing@ == "op_receiver_incarnation"@ && rollback@ == "op_rollback_receiver_incarnation"@); // checks incarnation_field_rule with receiver_incarnation_readback_client::linked_incarnation_field in receiver_incarnation_readback::readback_uses_each_operations_exact_phase_field
    }

    pub fn linked_receiver_reservation_fields() {
        let fields = receiver_reservation_fields();
        assert(fields@[0]@ == "op_receiver_incarnation"@ && fields@[1]@ == "op_rollback_receiver_incarnation"@); // checks receiver_reservation_fields_rule with receiver_incarnation_readback_client::linked_receiver_reservation_fields in receiver_incarnation_readback::reservation_fields_keep_executing_first
    }

    pub fn linked_receiver_reservation_epoch(proposed: u64, executing: Option<i64>, rollback: Option<i64>) {
        let actual = receiver_reservation_epoch(proposed, executing, rollback);
        let next = receiver_reservation_epoch(5, Some(8), Some(11));
        let unchanged = receiver_reservation_epoch(19, Some(8), Some(11));
        let overflow = receiver_reservation_epoch(19, Some(i64::MAX), None);
        let ghost exact = ((actual is None) == (executing == Some(i64::MAX) || rollback == Some(i64::MAX)))
            && (actual is Some ==> actual->0 >= proposed)
            && next == Some(12) && unchanged == Some(19) && overflow is None;
        assert(exact); // checks receiver_reservation_epoch_rule with receiver_incarnation_readback_client::linked_receiver_reservation_epoch in receiver_incarnation_readback::reservation_epoch_advances_past_both_legs
    }

    pub fn linked_receiver_binding(runtime_generation: u64, kind: MajorOpKind, fence: u64) {
        let expected = ReceiverExpected {
            operation_id: "revive-a", current_fence: 17, originating_fence: 13,
            phase: OpExecPhase::Executing, kind, owner_member: "member-a",
            runtime_id: "runtime-a", runtime_generation,
        };
        let bound = ReceiverBound {
            operation_id: "revive-a", fence, phase: OpExecPhase::Executing,
            record_member: "member-a", instance_id: "member-a", runtime_id: "runtime-a",
        };
        let retained = ReceiverRuntime {
            sandbox_id: "sbx-a", generation: 9, home_identity: "home-a", boot_id: "a",
        };
        let foreign = ReceiverRuntime {
            sandbox_id: "sbx-a", generation: 9, home_identity: "home-a", boot_id: "b",
        };
        let exact = receiver_binding_matches(&expected, &bound, &retained, &retained);
        let wrong_boot = receiver_binding_matches(&expected, &bound, &retained, &foreign);
        proof { reveal_strlit("a"); reveal_strlit("b"); }
        assert(exact == (fence == 17 || (kind is ReviveSandbox && 13 <= fence < 17 && runtime_generation == 9)) && !wrong_boot); // checks receiver_binding_rule with receiver_incarnation_readback_client::linked_receiver_binding in receiver_incarnation_readback::binding_checks_original_fence_and_full_runtime_identity
    }

    pub fn linked_receiver_refresh_required(kind: MajorOpKind) {
        let refresh = receiver_refresh_required(kind);
        let revive = receiver_refresh_required(MajorOpKind::ReviveSandbox);
        let update = receiver_refresh_required(MajorOpKind::UpdateSandboxImage);
        let retire = receiver_refresh_required(MajorOpKind::RetireSandbox);
        assert(refresh == (kind is ReviveSandbox || kind is UpdateSandboxImage) && revive && update && !retire); // checks receiver_refresh_required_rule with receiver_incarnation_readback_client::linked_receiver_refresh_required in receiver_incarnation_readback::only_revive_and_image_update_refresh_receivers
    }

    pub fn linked_receiver_refresh_lease(current_fence: u64, member: &str) {
        let previous = ReceiverRefreshLease {
            operation_id: "revive-a", kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            fence: 13, originating_fence: 11, member: "member-a", deadline_at_ms: 23,
        };
        let current = ReceiverRefreshLease {
            operation_id: "revive-a", kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            fence: current_fence, originating_fence: 11, member, deadline_at_ms: 23,
        };
        let wrong = ReceiverRefreshLease {
            operation_id: "revive-a", kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback,
            fence: 17, originating_fence: 11, member: "member-a", deadline_at_ms: 23,
        };
        let refresh = receiver_refresh_lease(&previous, &current);
        let same = receiver_refresh_lease(&previous, &previous);
        let refused = receiver_refresh_lease(&previous, &wrong);
        let ghost exact = ((refresh is SameFence) == (current_fence == 13))
            && ((refresh is ReviveSuccessor) == (current_fence > 13 && member@ == "member-a"@))
            && same is SameFence && refused is Refuse;
        assert(exact); // checks receiver_refresh_lease_rule with receiver_incarnation_readback_client::linked_receiver_refresh_lease in receiver_incarnation_readback::refresh_requires_the_original_revive_lineage
    }

    pub fn linked_receiver_refresh_action(previous_epoch: u64, current_epoch: u64) {
        let same = receiver_refresh_action(ReceiverRefreshLeaseMatch::SameFence, previous_epoch, current_epoch);
        let successor = receiver_refresh_action(ReceiverRefreshLeaseMatch::ReviveSuccessor, 9, 9);
        let refused = receiver_refresh_action(ReceiverRefreshLeaseMatch::Refuse, 9, 10);
        let ghost exact = ((same is Refuse) == (current_epoch < previous_epoch))
            && ((same is ReadBinding) == (current_epoch > previous_epoch))
            && ((same is UseCurrent) == (current_epoch == previous_epoch))
            && successor is ReadBinding && refused is Refuse;
        assert(exact); // checks receiver_refresh_action_rule with receiver_incarnation_readback_client::linked_receiver_refresh_action in receiver_incarnation_readback::replacement_fence_or_epoch_requires_a_binding_read
    }

    pub fn linked_receiver_owner_epoch(observed: Option<i64>, bound: u64, expected: u64) {
        let exact = receiver_owner_epoch_matches(observed, bound, expected);
        let admitted = receiver_owner_epoch_matches(Some(9), 9, 9);
        let foreign_owner = receiver_owner_epoch_matches(Some(9), 10, 9);
        let old_row = receiver_owner_epoch_matches(Some(8), 9, 9);
        let ghost valid = exact == (observed is Some && observed->0 as int == expected as int && bound == expected)
            && admitted && !foreign_owner && !old_row;
        assert(valid); // checks receiver_owner_epoch_rule with receiver_incarnation_readback_client::linked_receiver_owner_epoch in receiver_incarnation_readback::owner_epoch_requires_the_row_and_bound_owner
    }

    pub fn linked_receiver_reservation_record(predecessor: Option<i64>, reserved: Option<i64>) {
        proof { reveal_strlit("revive-a"); reveal_strlit("member-a"); }
        let record = ReceiverReservation {
            operation_id: "revive-a", operation_fence: 13, member: "member-a",
            revision: 0, generation: 9, predecessor_epoch: predecessor, reserved_epoch: reserved,
        };
        let exact = receiver_reservation_is_valid(&record);
        let invalid = ReceiverReservation {
            operation_id: "revive-a", operation_fence: 13, member: "member-a",
            revision: 0, generation: 9, predecessor_epoch: Some(9), reserved_epoch: Some(9),
        };
        let accepted = ReceiverReservation {
            operation_id: "revive-a", operation_fence: 13, member: "member-a",
            revision: 0, generation: 9, predecessor_epoch: Some(9), reserved_epoch: Some(10),
        };
        let refused = receiver_reservation_is_valid(&invalid);
        let admitted = receiver_reservation_is_valid(&accepted);
        let ghost eligible = (predecessor is Some ==> predecessor->0 > 0)
            && (reserved is Some ==> reserved->0 > 0)
            && (predecessor is Some && reserved is Some ==> predecessor->0 < reserved->0);
        assert(exact == eligible && !refused && admitted); // checks receiver_reservation_record_rule with receiver_incarnation_readback_client::linked_receiver_reservation_record in receiver_incarnation_readback::reservation_record_requires_an_advancing_positive_epoch
    }

    pub fn linked_receiver_owner_epoch_field(integer: i32) {
        let narrow = receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int32(integer));
        let absent = receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Absent);
        let wide = receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int64(4294967296));
        let wrong = receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Other);
        let negative = receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int64(-1));
        let ghost exact = (integer > 0 ==> narrow == Ok(Some(integer as i64)))
            && (integer <= 0 ==> narrow == Err(()))
            && absent == Ok(None) && wide == Ok(Some(4294967296i64))
            && wrong == Err(()) && negative == Err(());
        assert(exact); // checks receiver_owner_epoch_field_rule with receiver_incarnation_readback_client::linked_receiver_owner_epoch_field in receiver_incarnation_readback::owner_epoch_field_accepts_only_positive_bson_integers
    }

    pub fn linked_receiver_record_epoch(
        predecessor: Option<i64>, reserved: Option<i64>, bound: Option<i64>,
    ) {
        let highest = receiver_record_highest_epoch(predecessor, reserved, bound);
        let absent = receiver_record_highest_epoch(None, None, None);
        let bound_wins = receiver_record_highest_epoch(Some(13), Some(17), Some(25));
        let reservation_wins = receiver_record_highest_epoch(Some(13), Some(27), Some(25));
        let predecessor_wins = receiver_record_highest_epoch(Some(31), None, Some(25));
        let ghost keeps_the_binding = bound is Some ==> highest is Some && highest->0 >= bound->0;
        let ghost exact = keeps_the_binding && absent == None && bound_wins == Some(25)
            && reservation_wins == Some(27) && predecessor_wins == Some(31);
        assert(exact); // checks receiver_record_epoch_rule with receiver_incarnation_readback_client::linked_receiver_record_epoch in receiver_incarnation_readback::receiver_record_uses_the_greatest_observed_epoch
    }

    pub fn linked_receiver_row_reservation(revision: i64, row_revision: u64)
        requires revision >= 0,
    {
        let actual = receiver_row_matches_reservation("home-a", revision, "runtime-a", "home-a", row_revision, None);
        let attached = receiver_row_matches_reservation("home-a", 3, "runtime-a", "home-a", 3, Some("runtime-a"));
        let wrong_home = receiver_row_matches_reservation("home-a", 3, "runtime-a", "home-b", 3, None);
        let wrong_revision = receiver_row_matches_reservation("home-a", 3, "runtime-a", "home-a", 4, None);
        let wrong_runtime = receiver_row_matches_reservation("home-a", 3, "runtime-a", "home-a", 3, Some("runtime-b"));
        let ghost exact = actual == (row_revision as int == revision as int)
            && attached && !wrong_home && !wrong_revision && !wrong_runtime;
        assert(exact); // checks receiver_row_reservation_rule with receiver_incarnation_readback_client::linked_receiver_row_reservation in receiver_incarnation_readback::receiver_row_requires_exact_home_revision_and_recorded_runtime
    }

    pub fn linked_receiver_durable_epoch(observed: u64, predecessor: i64) {
        let present = receiver_durable_epoch(ReceiverWatermark::Present { retired: false, epoch: observed }, None);
        let retired = receiver_durable_epoch(ReceiverWatermark::Present { retired: true, epoch: 9 }, None);
        let continued = receiver_durable_epoch(ReceiverWatermark::Present { retired: true, epoch: 9 }, Some(predecessor));
        let absent = receiver_durable_epoch(ReceiverWatermark::Absent, None);
        let missing = receiver_durable_epoch(ReceiverWatermark::Unobserved, None);
        let original = receiver_durable_epoch(ReceiverWatermark::Unobserved, Some(predecessor));
        let ghost exact = present matches Ok(epoch) && epoch == observed;
        let ghost retired_refusal = retired matches Err(ReceiverWatermarkRefusal::Retired);
        let ghost missing_refusal = missing matches Err(ReceiverWatermarkRefusal::Missing);
        let ghost continued_epoch = continued matches Ok(epoch) && epoch == 9;
        let ghost absent_epoch = absent matches Ok(epoch) && epoch == 0;
        let ghost original_epoch = original matches Ok(epoch) && epoch == 0;
        assert(exact && retired_refusal && missing_refusal && continued_epoch && absent_epoch && original_epoch); // checks receiver_durable_epoch_rule with receiver_incarnation_readback_client::linked_receiver_durable_epoch in receiver_incarnation_readback::watermark_only_falls_back_with_a_recorded_predecessor
    }

    pub fn linked_receiver_next_owner_epoch(durable: i64, floor: i64) {
        let planned = receiver_next_owner_epoch(durable, Some(floor));
        let raised = receiver_next_owner_epoch(7, Some(15));
        let advanced = receiver_next_owner_epoch(7, Some(6));
        let exhausted = receiver_next_owner_epoch(i64::MAX, Some(15));
        let ghost exact = (durable == i64::MAX ==> planned == None)
            && (durable < i64::MAX && floor as int > durable as int + 1 ==> planned == Some(floor))
            && (durable < i64::MAX && floor as int <= durable as int + 1 ==> planned == Some((durable as int + 1) as i64));
        assert(exact && raised == Some(15) && advanced == Some(8) && exhausted == None); // checks receiver_next_owner_epoch_rule with receiver_incarnation_readback_client::linked_receiver_next_owner_epoch in receiver_incarnation_readback::owner_epoch_advances_to_the_reserved_floor_or_refuses_exhaustion
    }

    pub fn linked_receiver_bound_sandbox(
        stored: &ReceiverOwnerIdentity<'_>, selected: &ReceiverOwnerIdentity<'_>,
    ) {
        let admitted = receiver_bound_sandbox(stored, stored);
        let probed = receiver_bound_sandbox(stored, selected);
        let wrong_epoch = ReceiverOwnerIdentity {
            protocol: 1, instance_id: "owner-a", epoch: 10,
            runtime: ReceiverRuntime {
                sandbox_id: "sandbox-a", generation: 3, home_identity: "home-a", boot_id: "boot-a",
            },
        };
        let persisted = ReceiverOwnerIdentity {
            protocol: 1, instance_id: "owner-a", epoch: 9,
            runtime: ReceiverRuntime {
                sandbox_id: "sandbox-a", generation: 3, home_identity: "home-a", boot_id: "boot-a",
            },
        };
        let refused = receiver_bound_sandbox(&persisted, &wrong_epoch);
        let admitted_sandbox = receiver_bound_sandbox(&persisted, &persisted);
        let ghost exact = admitted matches Some(sandbox) && sandbox@ == stored.runtime.sandbox_id@;
        let ghost same_sandbox = admitted_sandbox matches Some(sandbox) && sandbox@ == "sandbox-a"@;
        let ghost refuses_boot = stored.runtime.boot_id@ != selected.runtime.boot_id@ ==> probed is None;
        assert(exact && same_sandbox && refuses_boot && refused is None); // checks receiver_bound_sandbox_rule with receiver_incarnation_readback_client::linked_receiver_bound_sandbox in receiver_incarnation_readback::durable_binding_returns_only_the_sandbox_for_the_exact_owner
    }

    pub fn linked_receiver_owner_read_plan(observed: Option<i64>, bound: u64, expected: u64) {
        let actual = receiver_owner_read_plan(observed, bound, expected);
        let max = receiver_owner_read_plan(Some(i64::MAX), i64::MAX as u64, i64::MAX as u64);
        let overflow = receiver_owner_read_plan(None, 8, i64::MAX as u64 + 1);
        let stale = receiver_owner_read_plan(Some(8), 9, 9);
        let ghost matches = match observed {
            Some(epoch) => epoch as int == expected as int && bound == expected,
            None => false,
        };
        let ghost exact = if expected as int > i64::MAX as int {
            actual is Err
        } else {
            actual == Ok(matches)
        };
        assert(exact && max == Ok(true) && overflow is Err && stale == Ok(false)); // checks receiver_owner_read_plan_rule with receiver_incarnation_readback_client::linked_receiver_owner_read_plan in receiver_incarnation_readback::bound_row_checks_epoch_before_the_exact_bson_owner
    }

    pub fn linked_receiver_reservation_pair(first: Option<i64>, second: Option<i64>) {
        let read = || -> (result: Result<Option<i64>, u8>) ensures result == Ok(second) { Ok(second) };
        proof { disclose_receiver_read(read, Ok::<Option<i64>, u8>(second)); }
        let preserved = read_receiver_reservation_pair(Ok(first), read);
        let executing_error = read_receiver_reservation_pair(Err(9u8), || -> (read: Result<Option<i64>, u8>)
            requires false,
            ensures read == Ok(second),
        { Ok(second) });
        let read = || -> (result: Result<Option<i64>, u8>) ensures result == Err(17u8) { Err(17u8) };
        proof { disclose_receiver_read(read, Err::<Option<i64>, u8>(17)); }
        let rollback_error = read_receiver_reservation_pair(Ok(first), read);
        let read = || -> (result: Result<Option<i64>, u8>) ensures result == Ok(Some(21i64)) { Ok(Some(21i64)) };
        proof { disclose_receiver_read(read, Ok::<Option<i64>, u8>(Some(21))); }
        let missing = read_receiver_reservation_pair(Ok(None), read);
        let ghost exact = preserved == Ok((first, second)) && executing_error == Err(9u8)
            && rollback_error == Err(17u8) && missing == Ok((None, Some(21i64)));
        assert(exact); // checks receiver_reservation_pair_rule with receiver_incarnation_readback_client::linked_receiver_reservation_pair in receiver_incarnation_readback::reservation_decoder_preserves_phase_order_and_first_refusal
    }

    pub fn linked_decoded_receiver_match(record: u8, threshold: u8, error: u8) {
        let validate = |input: u8| -> (read: Result<bool, u8>)
            ensures read == Ok(input == threshold) { Ok(input == threshold) };
        proof { disclose_receiver_input(validate, record, Ok::<bool, u8>(record == threshold)); }
        let observed = match_decoded_receiver(Ok(Some(record)), validate);
        let missing = match_decoded_receiver(Ok(None), |_: u8| -> (read: Result<bool, u8>)
            requires false,
            ensures read == Ok(true),
        { Ok(true) });
        let malformed = match_decoded_receiver(Err(error), |_: u8| -> (read: Result<bool, u8>)
            requires false,
            ensures read == Ok(true),
        { Ok(true) });
        let validate = |input: u8| -> (read: Result<bool, u8>) ensures read == Err(input) { Err(input) };
        proof { disclose_receiver_input(validate, 19u8, Err::<bool, u8>(19)); }
        let refused = match_decoded_receiver(Ok(Some(19u8)), validate);
        let ghost exact = observed == Ok(record == threshold) && missing == Ok(false)
            && malformed == Err(error) && refused == Err(19u8);
        assert(exact); // checks decoded_receiver_match_rule with receiver_incarnation_readback_client::linked_decoded_receiver_match in receiver_incarnation_readback::decoded_receiver_only_validates_the_present_record
    }

    pub fn linked_receiver_authorized_read(authorized: bool, absent: bool, failure: u8) {
        let read = || -> (result: Result<bool, u8>) ensures result == Ok(!absent) { Ok(!absent) };
        proof { disclose_receiver_read(read, Ok::<bool, u8>(!absent)); }
        let compare = read_receiver_if_authorized(authorized, read);
        let refused = read_receiver_if_authorized(false, || -> (result: Result<bool, u8>)
            requires false,
            ensures result == Ok(true),
        { Ok(true) });
        let read = || -> (result: Result<bool, u8>) ensures result == Err(failure) { Err(failure) };
        proof { disclose_receiver_read(read, Err::<bool, u8>(failure)); }
        let failed = read_receiver_if_authorized(true, read);
        let ghost exact = compare == Ok(authorized && !absent)
            && refused == Ok(false) && failed == Err(failure);
        assert(exact); // checks receiver_authorized_read_rule with receiver_incarnation_readback_client::linked_receiver_authorized_read in receiver_incarnation_readback::bound_owner_read_preserves_the_original_authorized_result
    }

    pub fn linked_receiver_refresh_claim(previous_epoch: u64, current_epoch: u64) {
        let skip_lease = || -> (matches: bool) requires false { true };
        let target = || -> (matches: bool) ensures matches { true };
        proof { disclose_receiver_read(target, true); }
        let changed_fence = receiver_refresh_claim_action(ReceiverRefreshLeaseMatch::ReviveSuccessor,
            previous_epoch, current_epoch, skip_lease, target);

        let lease = || -> (matches: bool) ensures matches { true };
        let target = || -> (matches: bool) ensures matches { true };
        proof {
            disclose_receiver_read(lease, true);
            disclose_receiver_read(target, true);
        }
        let same = receiver_refresh_claim_action(ReceiverRefreshLeaseMatch::SameFence, 9, 9, lease, target);

        let lease = || -> (matches: bool) ensures !matches { false };
        let skip_target = || -> (matches: bool) requires false { true };
        proof { disclose_receiver_read(lease, false); }
        let wrong_lease = receiver_refresh_claim_action(ReceiverRefreshLeaseMatch::SameFence, 9, 10, lease, skip_target);

        let skip_lease = || -> (matches: bool) requires false { true };
        let target = || -> (matches: bool) ensures !matches { false };
        proof { disclose_receiver_read(target, false); }
        let wrong_target = receiver_refresh_claim_action(ReceiverRefreshLeaseMatch::ReviveSuccessor, 9, 10, skip_lease, target);
        let ghost exact = (previous_epoch <= current_epoch ==> changed_fence is ReadBinding)
            && (previous_epoch > current_epoch ==> changed_fence is Refuse)
            && same is UseCurrent && wrong_lease is Refuse && wrong_target is Refuse;
        assert(exact); // checks receiver_refresh_claim_rule with receiver_incarnation_readback_client::linked_receiver_refresh_claim in receiver_incarnation_readback::refresh_checks_lease_and_target_before_replacement_binding
    }

    pub fn the_lineage_keeps_every_field(held: LeaseObservation<'_>) {
        let ghost seen = held;
        let lineage = refresh_lease(held);
        assert(lineage.operation_id == seen.id && lineage.kind == seen.kind && lineage.phase == seen.phase && lineage.fence == seen.fence && lineage.originating_fence == seen.origin && lineage.member == seen.owner && lineage.deadline_at_ms == seen.deadline_ms); // checks refresh_lease_rule with receiver_incarnation_readback_client::the_lineage_keeps_every_field in receiver_incarnation_readback::the_lineage_keeps_every_field_of_the_held_lease
    }

    /// The reached observations determine a single result.
    proof fn receiver_reservation_pair_has_one_answer<I, E, R: FnOnce() -> Result<Option<I>, E>>(
        executing: Result<Option<I>, E>, rollback: R,
        one: Result<(Option<I>, Option<I>), E>, other: Result<(Option<I>, Option<I>), E>,
    )
        requires
            receiver_reservation_rollback_answer(executing, rollback),
            receiver_reservation_pair_rule(executing, rollback, one),
            receiver_reservation_pair_rule(executing, rollback, other),
        ensures one == other,
    {
    }

    /// The reached observations determine a single result.
    proof fn decoded_receiver_validation_has_one_answer<I, E, R: FnOnce(I) -> Result<bool, E>>(
        decoded: Result<Option<I>, E>, validate: R,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            decoded_receiver_validation_answer(decoded, validate),
            decoded_receiver_match_rule(decoded, validate, one),
            decoded_receiver_match_rule(decoded, validate, other),
        ensures one == other,
    {
    }

    /// The reached observations determine a single result.
    proof fn authorized_receiver_read_has_one_answer<E, R: FnOnce() -> Result<bool, E>>(
        authorized: bool, read: R,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            authorized_receiver_read_answer(authorized, read),
            receiver_authorized_read_rule(authorized, read, one),
            receiver_authorized_read_rule(authorized, read, other),
        ensures one == other,
    {
    }

    /// The reached observations determine a single result.
    proof fn receiver_refresh_claim_has_one_answer<L: FnOnce() -> bool, T: FnOnce() -> bool>(
        lease: ReceiverRefreshLeaseMatch, previous: u64, current: u64, observed_lease: L, target: T,
        one: ReceiverRefreshAction, other: ReceiverRefreshAction,
    )
        requires
            receiver_refresh_claim_answers(lease, observed_lease, target),
            receiver_refresh_claim_rule(lease, previous, current, observed_lease, target, one),
            receiver_refresh_claim_rule(lease, previous, current, observed_lease, target, other),
        ensures one == other,
    {
    }

    proof fn reservation_pair_refuses_ambiguous_rollback<I, E, R: FnOnce() -> Result<Option<I>, E>>(
        executing: Option<I>, rollback: R, first: Result<Option<I>, E>, second: Result<Option<I>, E>,
    )
        requires
            first != second,
            rollback.ensures((), first),
            rollback.ensures((), second),
        ensures !receiver_reservation_rollback_answer(Ok(executing), rollback),
    {
    }

    proof fn receiver_validation_refuses_ambiguous_answer<I, E, R: FnOnce(I) -> Result<bool, E>>(
        record: I, validate: R, error: E,
    )
        requires
            validate.ensures((record,), Ok(true)),
            validate.ensures((record,), Err(error)),
        ensures !decoded_receiver_validation_answer(Ok(Some(record)), validate),
    {
    }

    proof fn authorized_receiver_read_refuses_success_and_error<E, R: FnOnce() -> Result<bool, E>>(
        read: R, error: E,
    )
        requires
            read.ensures((), Ok(true)),
            read.ensures((), Err(error)),
        ensures !authorized_receiver_read_answer(true, read),
    {
    }

    proof fn receiver_refresh_refuses_ambiguous_same_fence<L: FnOnce() -> bool, T: FnOnce() -> bool>(
        lease: L, target: T,
    )
        requires
            lease.ensures((), true),
            lease.ensures((), false),
        ensures !receiver_refresh_claim_answers(ReceiverRefreshLeaseMatch::SameFence, lease, target),
    {
    }
}
