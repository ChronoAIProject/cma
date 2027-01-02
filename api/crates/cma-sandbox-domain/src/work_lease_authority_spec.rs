use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn work_lease_read_rule<T, E>(
    observed: Option<Result<Option<T>, E>>,
    timed_out: E,
    missing: E,
    resolved: Result<T, E>,
) -> bool {
    match observed {
        None => resolved == Err(timed_out),
        Some(Err(error)) => resolved == Err(error),
        Some(Ok(None)) => resolved == Err(missing),
        Some(Ok(Some(value))) => resolved == Ok(value),
    }
}

pub open spec fn work_lease_lock_rule<T, Poison, E>(
    observed: Result<T, Poison>, conflict: E, resolved: Result<T, E>,
) -> bool {
    match observed {
        Ok(guard) => resolved == Ok(guard),
        Err(_) => resolved == Err(conflict),
    }
}

pub open spec fn work_parent_binding_rule(
    workspace_parent: Option<WorkParentIdentity<'_>>,
    observed: WorkParentIdentity<'_>,
    bound: bool,
) -> bool {
    bound <==> (workspace_parent matches Some(claimed)
        && (claimed.sandbox_id@, claimed.owner@) == (observed.sandbox_id@, observed.owner@))
}

pub open spec fn work_deadline_live_rule(closed: bool, remaining_ns: u128, live: bool) -> bool {
    !live <==> closed || remaining_ns == 0
}

pub open spec fn work_lease_grant_rule(
    granted_ns: u128,
    remaining_ns: u128,
    accepted: bool,
) -> bool {
    !accepted <==> remaining_ns == 0
        || granted_ns as int > WORK_LEASE_SECONDS as int * 1_000_000_000
}

pub open spec fn work_renewal_cutoff_rule(current_remaining_ns: u128, request_window: bool) -> bool {
    !request_window <==> current_remaining_ns as int
        <= WORK_RENEW_SECONDS as int * 1_000_000_000
}

#[verifier::prophetic]
pub open spec fn work_chain_live_prefix<T, E, Check: Fn(&Vec<T>, usize) -> Result<(), E>>(
    entries: &Vec<T>, check: Check, end: int,
) -> bool {
    forall |i: usize| (i as int) < end ==> #[trigger] check.ensures((entries, i), Ok(()))
}

#[verifier::prophetic]
pub open spec fn work_chain_checks_available<T, E, Check: Fn(&Vec<T>, usize) -> Result<(), E>>(
    chain: &Option<Vec<T>>, check: Check,
) -> bool {
    match chain {
        None => chain is None,
        Some(entries) => {
            &&& (forall |i: usize| i < entries@.len() ==> #[trigger] check.requires((entries, i)))
            &&& (forall |i: usize, one: Result<(), E>, other: Result<(), E>|
                i < entries@.len() && #[trigger] check.ensures((entries, i), one)
                    && #[trigger] check.ensures((entries, i), other) ==> one == other)
        },
    }
}

#[verifier::prophetic]
pub open spec fn work_chain_result_rule<T, E, Check: Fn(&Vec<T>, usize) -> Result<(), E>>(
    chain: &Option<Vec<T>>, check: Check, result: Result<Vec<T>, (usize, E)>,
) -> bool {
    match chain {
        None => result matches Ok(checked) && checked@.len() == 0,
        Some(entries) => match result {
            Ok(checked) => checked@ == entries@
                && work_chain_live_prefix(entries, check, entries@.len() as int),
            Err((index, error)) => {
                &&& index < entries@.len()
                &&& work_chain_live_prefix(entries, check, index as int)
                &&& check.ensures((entries, index), Err(error))
            },
        },
    }
}

}
