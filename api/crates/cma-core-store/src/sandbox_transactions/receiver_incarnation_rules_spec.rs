verus! {

/// The late check or read has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The check of this one value has at most one result, with its answer or its error.
#[verifier::prophetic]
pub open spec fn one_result_of<A, T, F: FnOnce(A) -> T>(check: F, value: A) -> bool {
    forall|one: T, other: T| #[trigger] check.ensures((value,), one) && #[trigger] check.ensures((value,), other) ==> one == other
}

/// The row names at most one Sandbox, or fails with one error.
#[verifier::prophetic]
pub open spec fn one_row_id<'a, E, F: FnOnce() -> Result<&'a str, E>>(row_id: F) -> bool {
    forall|one: Result<&'a str, E>, other: Result<&'a str, E>| #[trigger] row_id.ensures((), one) && #[trigger] row_id.ensures((), other)
        ==> match (one, other) { (Ok(a), Ok(b)) => a@ == b@, (Err(a), Err(b)) => a == b, _ => false }
}

pub open spec fn same_receiver_leg_rule<O>(
    held: &ReceiverClaim<'_, O>, proposed: &ReceiverClaim<'_, O>, same: bool,
) -> bool {
    same <==> (held.operation_id@, held.operation_fence, held.phase, held.member@)
        == (proposed.operation_id@, proposed.operation_fence, proposed.phase, proposed.member@)
}

pub open spec fn same_reserved_runtime_rule<O>(
    held: &ReceiverClaim<'_, O>, proposed: &ReceiverClaim<'_, O>, same: bool,
) -> bool {
    same <==> (held.revision, held.runtime_id@, held.generation, held.home_identity@)
        == (proposed.revision, proposed.runtime_id@, proposed.generation, proposed.home_identity@)
}

/// The boot named by the write, the expected epoch and the row epoch all agree with the bound record.
pub open spec fn bound_receiver_settled<B, O>(
    claim: ReceiverClaim<'_, O>, boot: Option<(B, &ReceiverRuntime<'_>)>,
    expected: Option<i64>, current: Option<i64>,
) -> bool {
    &&& claim.bound matches Some(bound)
    &&& boot matches Some((_, boot)) ==> {
        &&& (boot.sandbox_id@, boot.generation) == (bound.runtime.sandbox_id@, bound.runtime.generation)
        &&& (boot.home_identity@, boot.boot_id@) == (bound.runtime.home_identity@, bound.runtime.boot_id@)
    }
    &&& expected == claim.predecessor_epoch || expected == current
    &&& current matches Some(epoch) && epoch as int == bound.epoch as int
}

#[verifier::prophetic]
pub open spec fn receiver_step_rule<R, B, O, E, F: FnOnce(O) -> Result<bool, E>>(
    held: Option<(R, ReceiverClaim<'_, O>)>, proposed: &ReceiverClaim<'_, O>,
    boot: Option<(B, &ReceiverRuntime<'_>)>, expected: Option<i64>, current: Option<i64>,
    same_owner: F, step: Result<ReceiverStep<R, B>, E>,
) -> bool {
    let own_leg = held is Some && same_receiver_leg_rule(&(held->0).1, proposed, true);
    let own = own_leg && same_reserved_runtime_rule(&(held->0).1, proposed, true);
    let settled = own && bound_receiver_settled((held->0).1, boot, expected, current);
    let open = own && (held->0).1.bound is None && (held->0).1.predecessor_epoch == current;
    let same_epochs = proposed.bound is None
        && ((held->0).1.predecessor_epoch, (held->0).1.reserved_epoch)
            == (proposed.predecessor_epoch, proposed.reserved_epoch);
    if settled {
        exists |owner: Result<bool, E>| #[trigger] same_owner.ensures(((held->0).1.bound->0.owner,), owner)
            && match owner {
                Ok(true) => step == Ok::<_, E>(ReceiverStep::<R, B>::Replay((held->0).0)),
                Ok(false) => step == Ok::<_, E>(ReceiverStep::<R, B>::Superseded),
                Err(error) => step == Err::<ReceiverStep<R, B>, E>(error),
            }
    } else {
        step matches Ok(step) && match step {
            ReceiverStep::Replay(record) => open && boot is None && record == (held->0).0,
            ReceiverStep::Bind(bound) => open && same_epochs && current == expected
                && boot is Some && bound == (boot->0).0,
            ReceiverStep::Reserve => !own_leg && boot is None && current == expected,
            ReceiverStep::Superseded => {
                &&& !(open && boot is None)
                &&& !(open && same_epochs && current == expected)
                &&& !(!own_leg && boot is None && current == expected)
            },
        }
    }
}

pub open spec fn other_incarnation_field_rule(phase: OpExecPhase, field: &str) -> bool {
    &&& phase is Executing ==> field@ == "op_rollback_receiver_incarnation"@
    &&& phase is FencingRollback ==> field@ == "op_receiver_incarnation"@
}

pub open spec fn same_home_epoch(record: Option<HomeEpoch<'_>>, home: &str) -> Option<i64> {
    if record is Some && record->0.home_identity@ == home@ { record->0.highest } else { None }
}

pub open spec fn next_reserved_epoch_rule(
    held: Option<HomeEpoch<'_>>, other: Option<HomeEpoch<'_>>, home: &str, current: Option<i64>,
    next: Result<Option<i64>, EpochExhausted>,
) -> bool {
    let known = seq![same_home_epoch(held, home), same_home_epoch(other, home), current];
    &&& next is Err <==> known.contains(Some(i64::MAX))
    &&& next == Ok::<Option<i64>, EpochExhausted>(None) <==> known =~= seq![None, None, None]
    &&& next matches Ok(Some(epoch)) ==> {
        &&& known.contains(Some((epoch - 1) as i64))
        &&& forall |i: int| 0 <= i < 3 && #[trigger] known[i] is Some ==> known[i]->0 < epoch
    }
}

pub open spec fn expected_receiver_epoch_rule(
    owner_epoch: u64, expected: Result<Option<i64>, EpochOutOfRange>,
) -> bool {
    &&& expected is Err <==> owner_epoch as int > i64::MAX as int
    &&& expected matches Ok(epoch) ==> {
        &&& epoch is None <==> owner_epoch == 0
        &&& epoch is Some ==> epoch->0 as int == owner_epoch as int
    }
}

pub open spec fn reserved_generation_rule(
    kind: MajorOpKind, phase: OpExecPhase, generation: u64, reserved: Option<u64>,
) -> bool {
    let successor = kind is UpdateSandboxImage && phase is FencingRollback;
    &&& phase is Executing ==> reserved == Some(generation)
    &&& phase is FencingRollback ==> (reserved is Some <==> successor && generation < u64::MAX)
    &&& successor && reserved is Some ==> reserved->0 as int == generation as int + 1
}

#[verifier::prophetic]
pub open spec fn reservation_admitted_rule<O, F: FnOnce(&str) -> bool>(
    operation: &ReceiverOperation<'_>, proposed: &ReceiverClaim<'_, O>, valid_home: F, admitted: bool,
) -> bool {
    let held = {
        &&& *operation.resource is Sandbox
        &&& (proposed.operation_id@, proposed.member@, proposed.phase)
            == (operation.operation_id@, operation.owner_member@, operation.phase)
        &&& proposed.operation_fence as int == operation.fence as int
        &&& proposed.generation >= 0
        &&& reserved_generation_rule(operation.kind, operation.phase, operation.runtime_generation,
            Some(proposed.generation as u64))
        &&& proposed.runtime_id@.len() > 0
    };
    if held { valid_home.ensures((proposed.home_identity,), admitted) } else { !admitted }
}

pub open spec fn boot_matches_reservation_rule(
    sandbox_id: &str, reserved_runtime: &str, boot_sandbox: &str, boot_runtime: &str, matches: bool,
) -> bool {
    matches <==> (boot_sandbox@, boot_runtime@) == (sandbox_id@, reserved_runtime@)
}

/// The owner epoch for one read watermark. The first refusal in this order wins.
pub open spec fn next_owner_epoch<E>(
    watermark: ReceiverWatermark, predecessor: Option<i64>, floor: Option<i64>,
) -> Result<u64, OwnerEpochRefusal<E>> {
    let durable = match watermark {
        ReceiverWatermark::Present { epoch, .. } => epoch as int,
        _ => 0,
    };
    let floor = if floor is Some { floor->0 as int } else { 0 };
    if watermark is Unobserved && predecessor is None {
        Err(OwnerEpochRefusal::Missing)
    } else if (watermark matches ReceiverWatermark::Present { retired: true, .. }) && predecessor is None {
        Err(OwnerEpochRefusal::Retired)
    } else if durable > i64::MAX as int {
        Err(OwnerEpochRefusal::OutOfRange)
    } else if durable == i64::MAX as int {
        Err(OwnerEpochRefusal::Exhausted)
    } else {
        Ok((if floor > durable + 1 { floor } else { durable + 1 }) as u64)
    }
}

#[verifier::prophetic]
pub open spec fn owner_epoch_refusal_rule<O, E, F: FnOnce() -> Result<ReceiverWatermark, E>>(
    reserved: &ReceiverClaim<'_, O>, boot: &ReceiverRuntime<'_>, observe: F,
    epoch: Result<u64, OwnerEpochRefusal<E>>,
) -> bool {
    if reserved.generation as int != boot.generation as int || reserved.home_identity@ != boot.home_identity@ {
        epoch == Err::<u64, OwnerEpochRefusal<E>>(OwnerEpochRefusal::OtherReceiver)
    } else {
        exists |seen: Result<ReceiverWatermark, E>| #[trigger] observe.ensures((), seen) && match seen {
            Err(error) => epoch == Err::<u64, OwnerEpochRefusal<E>>(OwnerEpochRefusal::Watermark(error)),
            Ok(watermark) => epoch
                == next_owner_epoch::<E>(watermark, reserved.predecessor_epoch, reserved.reserved_epoch),
        }
    }
}

pub open spec fn receiver_receipt_rule<B>(
    binding: Option<B>, predecessor: Option<i64>, receipt: ReceiverReceipt<B>,
) -> bool {
    match receipt {
        ReceiverReceipt::Bound(owner) => binding == Some(owner),
        ReceiverReceipt::Reserved(epoch) => binding is None && epoch == predecessor,
    }
}

#[verifier::prophetic]
pub open spec fn bound_row_matches_rule<'a, E, F: FnOnce() -> Result<&'a str, E>>(
    bound: Option<&str>, row_id: F, matches: Result<bool, E>,
) -> bool {
    match bound {
        None => matches == Ok::<bool, E>(false),
        Some(bound) => exists |id: Result<&'a str, E>| #[trigger] row_id.ensures((), id) && match id {
            Ok(id) => matches == Ok::<bool, E>(id@ == bound@),
            Err(error) => matches == Err::<bool, E>(error),
        },
    }
}

pub open spec fn confirmed_record_rule<T>(known: Confirmed<T>, record: Option<T>) -> bool {
    match known {
        Confirmed::Applied(value) | Confirmed::Replayed(value) => record == Some(value),
        Confirmed::StaleFence | Confirmed::Superseded => record is None,
    }
}

pub open spec fn field_guard_rule<T>(stored: Option<T>, guard: FieldGuard<T>) -> bool {
    match guard {
        FieldGuard::Exact(value) => stored == Some(value),
        FieldGuard::Absent => stored is None,
    }
}

} // verus!
