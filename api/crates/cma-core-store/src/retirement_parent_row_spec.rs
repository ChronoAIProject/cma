verus! {

#[verifier::prophetic]
pub open spec fn retirement_parent_row_answers<
    A, S, B, T, L, E,
    F: FnOnce() -> Option<B>, P: FnOnce(B) -> Result<S, E>, G: FnOnce() -> Result<i64, E>,
    H: FnOnce() -> RetirementParentLease<T>, D: FnOnce(T) -> Result<L, E>,
>(
    aggregate: Result<A, E>, status: F, decode_status: P, revision: G, lease: H, decode_lease: D,
) -> bool {
    aggregate.is_ok() ==> {
        &&& crate::rules::answers_one_result(status)
        &&& forall|raw: B| #[trigger] status.ensures((), Some(raw)) ==> {
            &&& crate::rules::answers_one_result_to(decode_status, raw)
            &&& forall|state: S| #[trigger] decode_status.ensures((raw,), Ok(state)) ==> {
                &&& crate::rules::answers_one_result(revision)
                &&& forall|number: i64| #[trigger] revision.ensures((), Ok(number)) ==> {
                    &&& crate::rules::answers_one_result(lease)
                    &&& forall|value: T| #[trigger] lease.ensures((), RetirementParentLease::Stored(value))
                        ==> crate::rules::answers_one_result_to(decode_lease, value)
                }
            }
        }
    }
}

#[verifier::prophetic]
pub open spec fn retirement_parent_lease_result<
    T, L, E, H: FnOnce() -> RetirementParentLease<T>, D: FnOnce(T) -> Result<L, E>,
>(
    lease: H, decode_lease: D, result: Result<Option<L>, E>,
) -> bool {
    ||| (lease.ensures((), RetirementParentLease::Missing)
            || lease.ensures((), RetirementParentLease::Null)) && result == Ok(None)
    ||| exists|value: T| #[trigger] lease.ensures((), RetirementParentLease::Stored(value))
        && match result {
            Ok(Some(retained)) => decode_lease.ensures((value,), Ok(retained)),
            Err(error) => decode_lease.ensures((value,), Err(error)),
            Ok(None) => !lease.ensures((), RetirementParentLease::Stored(value)),
        }
}

#[verifier::prophetic]
pub open spec fn retirement_parent_row_result<
    A, S, B, T, L, E,
    F: FnOnce() -> Option<B>, P: FnOnce(B) -> Result<S, E>, G: FnOnce() -> Result<i64, E>,
    H: FnOnce() -> RetirementParentLease<T>, D: FnOnce(T) -> Result<L, E>,
>(
    aggregate: Result<A, E>, status: F, decode_status: P, missing_status: E,
    revision: G, lease: H, decode_lease: D,
    result: Result<(A, S, i64, Option<L>), E>,
) -> bool {
    match aggregate {
        Err(error) => result == Err(error),
        Ok(parent) => match result {
            Ok((actual, state, number, retained)) => {
                &&& actual == parent
                &&& exists|raw: B| #[trigger] status.ensures((), Some(raw))
                    && decode_status.ensures((raw,), Ok(state))
                &&& revision.ensures((), Ok(number))
                &&& retirement_parent_lease_result(lease, decode_lease, Ok(retained))
            }
            Err(error) => {
                ||| status.ensures((), None) && error == missing_status
                ||| exists|raw: B| #[trigger] status.ensures((), Some(raw)) && {
                    ||| decode_status.ensures((raw,), Err(error))
                    ||| exists|state: S| #[trigger] decode_status.ensures((raw,), Ok(state)) && {
                        ||| revision.ensures((), Err(error))
                        ||| exists|number: i64| #[trigger] revision.ensures((), Ok(number))
                            && retirement_parent_lease_result(lease, decode_lease, Err(error))
                    }
                }
            }
        }
    }
}


#[verifier::prophetic]
pub open spec fn retirement_clock_answers<
    T, D, F: FnOnce(u64) -> Option<T>, A: FnOnce(T, D) -> Option<T>,
>(
    now: i64, elapsed: &D, from_epoch: F, add: A,
) -> bool {
    now >= 0 ==> {
        let millis = now as u64;
        &&& crate::rules::answers_one_result_to(from_epoch, millis)
        &&& forall|start: T| #[trigger] from_epoch.ensures((millis,), Some(start))
            ==> crate::rules::answers_one_result_for(add, start, *elapsed)
    }
}

#[verifier::prophetic]
pub open spec fn retirement_clock_result<
    T, D, F: FnOnce(u64) -> Option<T>, A: FnOnce(T, D) -> Option<T>,
>(
    now: i64, elapsed: &D, from_epoch: F, add: A, out: &Result<T, RetirementTimeRefusal>,
) -> bool {
    if now < 0 {
        *out == Err(RetirementTimeRefusal::BeforeEpoch)
    } else {
        let millis = now as u64;
        match out {
            Ok(final_time) => exists|start: T| #[trigger] from_epoch.ensures((millis,), Some(start))
                && add.ensures((start, *elapsed), Some(*final_time)),
            Err(RetirementTimeRefusal::Overflow) => from_epoch.ensures((millis,), None)
                || exists|start: T| #[trigger] from_epoch.ensures((millis,), Some(start))
                    && add.ensures((start, *elapsed), None),
            Err(RetirementTimeRefusal::BeforeEpoch) => now < 0,
        }
    }
}

}
