verus! {
    pub open spec fn incarnation_field_rule(phase: OpExecPhase, field: &str) -> bool {
        &&& (phase is Executing) <==> field@ == "op_receiver_incarnation"@
        &&& (phase is FencingRollback) <==> field@ == "op_rollback_receiver_incarnation"@
    }

    pub open spec fn receiver_reservation_fields_rule(fields: [&str; 2]) -> bool {
        &&& fields@[0]@ == "op_receiver_incarnation"@
        &&& fields@[1]@ == "op_rollback_receiver_incarnation"@
    }

    pub open spec fn receiver_reservation_epoch_rule(
        proposed: u64, executing: Option<i64>, rollback: Option<i64>, epoch: Option<u64>,
    ) -> bool {
        let exhausted = executing == Some(i64::MAX) || rollback == Some(i64::MAX);
        &&& (epoch is None) <==> exhausted
        &&& epoch matches Some(next) ==> {
            let empty = executing is None && rollback is None;
            &&& next >= proposed
            &&& empty ==> next == proposed
            &&& !empty ==> exists|highest: i64| {
                &&& (executing == Some(highest) || rollback == Some(highest))
                &&& (executing is Some ==> executing->0 <= highest)
                &&& (rollback is Some ==> rollback->0 <= highest)
                &&& next >= (highest + 1) as u64
                &&& (next == proposed || next == (highest + 1) as u64)
            }
        }
    }

    pub open spec fn receiver_binding_rule(
        expected: &ReceiverExpected<'_>, bound: &ReceiverBound<'_>,
        retained: &ReceiverRuntime<'_>, receiver: &ReceiverRuntime<'_>, matches: bool,
    ) -> bool {
        let original_receiver = expected.kind is ReviveSandbox && expected.phase is Executing
            && expected.originating_fence <= bound.fence < expected.current_fence
            && receiver.generation == expected.runtime_generation;
        matches <==> {
            &&& (bound.operation_id@, bound.phase, bound.runtime_id@)
                == (expected.operation_id@, expected.phase, expected.runtime_id@)
            &&& bound.record_member@ == expected.owner_member@
            &&& bound.instance_id@ == expected.owner_member@
            &&& (retained.sandbox_id@, retained.generation, retained.home_identity@, retained.boot_id@)
                == (receiver.sandbox_id@, receiver.generation, receiver.home_identity@, receiver.boot_id@)
            &&& bound.fence > 0
            &&& (bound.fence == expected.current_fence || original_receiver)
        }
    }

    pub open spec fn receiver_refresh_required_rule(kind: MajorOpKind, refresh: bool) -> bool {
        refresh <==> kind is ReviveSandbox || kind is UpdateSandboxImage
    }

    pub open spec fn refresh_lease_rule(held: LeaseObservation<'_>, lineage: ReceiverRefreshLease<'_>) -> bool {
        &&& lineage.operation_id == held.id
        &&& lineage.kind == held.kind
        &&& lineage.phase == held.phase
        &&& lineage.fence == held.fence
        &&& lineage.originating_fence == held.origin
        &&& lineage.member == held.owner
        &&& lineage.deadline_at_ms == held.deadline_ms
    }

    pub open spec fn receiver_refresh_lease_rule(
        previous: &ReceiverRefreshLease<'_>, current: &ReceiverRefreshLease<'_>,
        action: ReceiverRefreshLeaseMatch,
    ) -> bool {
        let previous_lineage = (previous.operation_id@, previous.originating_fence,
            previous.member@, previous.deadline_at_ms);
        let current_lineage = (current.operation_id@, current.originating_fence,
            current.member@, current.deadline_at_ms);
        let successor = current.fence > previous.fence
            && previous.kind is ReviveSandbox && current.kind is ReviveSandbox
            && previous.phase is Executing && current.phase is Executing
            && current_lineage == previous_lineage;
        &&& (action is SameFence) <==> current.fence == previous.fence
        &&& (action is ReviveSuccessor) <==> successor
        &&& (action is Refuse) <==> current.fence != previous.fence && !successor
    }

    pub open spec fn receiver_refresh_action_rule(
        lease: ReceiverRefreshLeaseMatch, previous_epoch: u64, current_epoch: u64,
        action: ReceiverRefreshAction,
    ) -> bool {
        &&& (action is Refuse) <==> lease is Refuse || current_epoch < previous_epoch
        &&& (action is UseCurrent) <==> lease is SameFence && current_epoch == previous_epoch
        &&& (action is ReadBinding) <==> (!(lease is Refuse) && current_epoch > previous_epoch)
            || (lease is ReviveSuccessor && current_epoch == previous_epoch)
    }

    pub open spec fn receiver_owner_epoch_rule(
        observed: Option<i64>, bound: u64, expected: u64, matches: bool,
    ) -> bool {
        matches <==> observed is Some && observed->0 as int == expected as int && bound == expected
    }

    pub open spec fn receiver_reservation_record_rule(
        reservation: &ReceiverReservation<'_>, valid: bool,
    ) -> bool {
        let predecessor = reservation.predecessor_epoch;
        let reserved = reservation.reserved_epoch;
        valid <==> {
            &&& reservation.operation_id@.len() > 0 && reservation.member@.len() > 0
            &&& reservation.operation_fence > 0 && reservation.generation > 0
            &&& reservation.revision >= 0
            &&& predecessor is Some ==> predecessor->0 > 0
            &&& reserved is Some ==> reserved->0 > 0
            &&& predecessor is Some && reserved is Some ==> predecessor->0 < reserved->0
        }
    }

    pub open spec fn receiver_owner_epoch_field_rule(
        field: ReceiverOwnerEpochField, epoch: Result<Option<i64>, ()>,
    ) -> bool {
        let integer = match field {
            ReceiverOwnerEpochField::Int32(value) => Some(value as int),
            ReceiverOwnerEpochField::Int64(value) => Some(value as int),
            _ => None,
        };
        let positive = integer is Some && integer->0 > 0;
        &&& field is Absent ==> epoch == Ok(None)
        &&& positive ==> epoch == Ok(Some(integer->0 as i64))
        &&& !(field is Absent) && !positive ==> epoch == Err(())
    }

    pub open spec fn receiver_record_epoch_rule(
        predecessor: Option<i64>, reserved: Option<i64>, bound: Option<i64>, highest: Option<i64>,
    ) -> bool {
        &&& (highest is None) <==> (predecessor is None && reserved is None && bound is None)
        &&& highest matches Some(epoch) ==> {
            &&& (predecessor == Some(epoch) || reserved == Some(epoch) || bound == Some(epoch))
            &&& predecessor is Some ==> predecessor->0 <= epoch
            &&& reserved is Some ==> reserved->0 <= epoch
            &&& bound is Some ==> bound->0 <= epoch
        }
    }

    pub open spec fn receiver_row_reservation_rule(
        reserved_home: &str, reserved_revision: i64, reserved_runtime: &str,
        row_home: &str, row_revision: u64, retained_runtime: Option<&str>, matches: bool,
    ) -> bool {
        let decoded_revision = if reserved_revision >= 0 {
            reserved_revision as int
        } else {
            reserved_revision as int + u64::MAX as int + 1
        };
        matches <==> {
            &&& row_home@ == reserved_home@
            &&& row_revision as int == decoded_revision
            &&& retained_runtime is Some ==> retained_runtime->0@ == reserved_runtime@
        }
    }

    pub open spec fn receiver_durable_epoch_rule(
        watermark: ReceiverWatermark, predecessor: Option<i64>,
        result: Result<u64, ReceiverWatermarkRefusal>,
    ) -> bool {
        let unknown = watermark is Unobserved && predecessor is None;
        let retired = (watermark matches ReceiverWatermark::Present { retired: true, .. })
            && predecessor is None;
        let observed = match watermark {
            ReceiverWatermark::Present { epoch, .. } => epoch,
            _ => 0u64,
        };
        &&& (result matches Err(error) && error is Missing) <==> unknown
        &&& (result matches Err(error) && error is Retired) <==> retired
        &&& (result is Ok) <==> !unknown && !retired
        &&& result matches Ok(epoch) ==> epoch == observed
    }

    pub open spec fn receiver_next_owner_epoch_rule(
        durable: i64, reserved: Option<i64>, epoch: Option<i64>,
    ) -> bool {
        let floor = if reserved is Some { reserved->0 as int } else { 0 };
        &&& (epoch is None) <==> durable == i64::MAX
        &&& epoch matches Some(value) ==> {
            &&& value as int > durable as int
            &&& value as int >= floor
            &&& (value as int == durable as int + 1 || value as int == floor)
        }
    }

    pub open spec fn receiver_bound_sandbox_rule(
        stored: &ReceiverOwnerIdentity<'_>, selected: &ReceiverOwnerIdentity<'_>,
        result: Option<&str>,
    ) -> bool {
        let receiver = |identity: &ReceiverOwnerIdentity<'_>| {
            (identity.runtime.sandbox_id@, identity.runtime.generation,
             identity.runtime.home_identity@, identity.runtime.boot_id@)
        };
        let owner = |identity: &ReceiverOwnerIdentity<'_>| {
            (identity.protocol, identity.instance_id@, identity.epoch)
        };
        let agrees = owner(stored) == owner(selected) && receiver(stored) == receiver(selected);
        &&& agrees ==> (result matches Some(sandbox) && sandbox@ == stored.runtime.sandbox_id@)
        &&& !agrees ==> result is None
    }

    pub open spec fn receiver_owner_read_plan_rule(
        observed: Option<i64>, bound: u64, expected: u64, result: Result<bool, ()>,
    ) -> bool {
        &&& (result is Err) <==> expected as int > i64::MAX as int
        &&& result matches Ok(compare) ==> receiver_owner_epoch_rule(observed, bound, expected, compare)
    }

    #[verifier::prophetic]
    pub open spec fn receiver_reservation_pair_rule<I, E, F: FnOnce() -> Result<Option<I>, E>>(
        executing: Result<Option<I>, E>, rollback: F, result: Result<(Option<I>, Option<I>), E>,
    ) -> bool {
        match executing {
            Err(error) => result == Err(error),
            Ok(first) => exists |decoded: Result<Option<I>, E>| #[trigger] rollback.ensures((), decoded)
                && match decoded {
                    Err(error) => result == Err(error),
                    Ok(second) => result == Ok((first, second)),
                },
        }
    }

    #[verifier::prophetic]
    pub open spec fn decoded_receiver_match_rule<I, E, F: FnOnce(I) -> Result<bool, E>>(
        decoded: Result<Option<I>, E>, validate: F, result: Result<bool, E>,
    ) -> bool {
        match decoded {
            Err(error) => result == Err(error),
            Ok(None) => result == Ok(false),
            Ok(Some(record)) => validate.ensures((record,), result),
        }
    }

    #[verifier::prophetic]
    pub open spec fn receiver_authorized_read_rule<E, F: FnOnce() -> Result<bool, E>>(
        authorized: bool, read: F, result: Result<bool, E>,
    ) -> bool {
        &&& !authorized ==> result == Ok(false)
        &&& authorized ==> read.ensures((), result)
    }

    #[verifier::prophetic]
    pub open spec fn refreshed_target_action_rule<T: FnOnce() -> bool>(
        lease: ReceiverRefreshLeaseMatch, previous_epoch: u64, current_epoch: u64,
        target_matches: T, action: ReceiverRefreshAction,
    ) -> bool {
        exists |same_target: bool| #[trigger] target_matches.ensures((), same_target)
            && if same_target {
                receiver_refresh_action_rule(lease, previous_epoch, current_epoch, action)
            } else {
                action is Refuse
            }
    }

    #[verifier::prophetic]
    pub open spec fn receiver_refresh_claim_rule<L: FnOnce() -> bool, T: FnOnce() -> bool>(
        lease: ReceiverRefreshLeaseMatch, previous_epoch: u64, current_epoch: u64,
        lease_matches: L, target_matches: T, action: ReceiverRefreshAction,
    ) -> bool {
        match lease {
            ReceiverRefreshLeaseMatch::Refuse => action is Refuse,
            ReceiverRefreshLeaseMatch::SameFence =>
                exists |same_lease: bool| #[trigger] lease_matches.ensures((), same_lease)
                    && if same_lease {
                        refreshed_target_action_rule(lease, previous_epoch, current_epoch, target_matches, action)
                    } else {
                        action is Refuse
                    },
            ReceiverRefreshLeaseMatch::ReviveSuccessor =>
                refreshed_target_action_rule(lease, previous_epoch, current_epoch, target_matches, action),
        }
    }

    #[verifier::prophetic]
    pub open spec fn receiver_reservation_rollback_answer<I, E, R: FnOnce() -> Result<Option<I>, E>>(
        executing: Result<Option<I>, E>, rollback: R,
    ) -> bool {
        executing.is_ok() ==> receiver_read_answers_once(rollback)
    }

    #[verifier::prophetic]
    pub open spec fn decoded_receiver_validation_answer<I, E, R: FnOnce(I) -> Result<bool, E>>(
        decoded: Result<Option<I>, E>, validate: R,
    ) -> bool {
        decoded matches Ok(Some(record)) ==> receiver_input_answers_once(validate, record)
    }

    #[verifier::prophetic]
    pub open spec fn authorized_receiver_read_answer<E, R: FnOnce() -> Result<bool, E>>(
        authorized: bool, read: R,
    ) -> bool {
        authorized ==> receiver_read_answers_once(read)
    }

    #[verifier::prophetic]
    pub open spec fn receiver_refresh_claim_answers<L: FnOnce() -> bool, T: FnOnce() -> bool>(
        lease: ReceiverRefreshLeaseMatch, lease_matches: L, target_matches: T,
    ) -> bool {
        &&& (lease is SameFence ==> receiver_read_answers_once(lease_matches))
        &&& ((lease is ReviveSuccessor || lease is SameFence && lease_matches.ensures((), true))
            ==> receiver_read_answers_once(target_matches))
    }

    /// A reached observation gives one complete result, including any error.
    #[verifier::prophetic]
    pub open spec fn receiver_read_answers_once<T, F: FnOnce() -> T>(read: F) -> bool {
        &&& read.requires(())
        &&& exists |answer: T| #[trigger] read.ensures((), answer)
        &&& forall |first: T, second: T|
            #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
                ==> first == second
    }

    /// A reached observation gives one complete result for the actual input.
    #[verifier::prophetic]
    pub open spec fn receiver_input_answers_once<I, T, F: FnOnce(I) -> T>(read: F, input: I) -> bool {
        &&& read.requires((input,))
        &&& exists |answer: T| #[trigger] read.ensures((input,), answer)
        &&& forall |first: T, second: T|
            #[trigger] read.ensures((input,), first) && #[trigger] read.ensures((input,), second)
                ==> first == second
    }
}
