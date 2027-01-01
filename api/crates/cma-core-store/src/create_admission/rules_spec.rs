verus! {

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

pub open spec fn is_named(stored: Option<&str>, expected: &str) -> bool {
    stored is Some && stored->0@ == expected@
}

pub open spec fn create_row_text_rule(stored: Option<&str>, expected: &str, named: bool) -> bool {
    named <==> is_named(stored, expected)
}

pub open spec fn create_kind_rule(prepared: bool, kind: MajorOpKind) -> bool {
    if prepared { kind is ClaimPreparedSandbox } else { kind is ProvisionSandbox }
}

pub open spec fn create_source_rule<C>(
    kind: MajorOpKind, runtime: Option<Option<u64>>, claim: Option<(C, u64)>, source: Option<CreateSource<C>>,
) -> bool {
    let cold = kind is ProvisionSandbox && runtime is None;
    let prepared = kind is ClaimPreparedSandbox && runtime is Some && runtime->0 is Some && runtime->0->0 > 0
        && claim is Some && (claim->0).1 == runtime->0->0;
    match source {
        Some(source) => if cold {
            source.generation == 1 && source.claim is None
        } else {
            prepared && source.generation == runtime->0->0 && source.claim == Some((claim->0).0)
        },
        None => !cold && !prepared,
    }
}

pub open spec fn create_fence_rule(kind: MajorOpKind, first: u64, warm_receiver: Option<u64>, fence: Option<u64>) -> bool {
    match warm_receiver {
        None => fence == Some(first),
        Some(warm) => match fence {
            Some(fence) => kind is ClaimPreparedSandbox && warm != 0 && fence == warm + 1 && fence < i64::MAX,
            None => !(kind is ClaimPreparedSandbox) || warm == 0 || warm + 1 >= i64::MAX,
        },
    }
}

pub open spec fn create_deadline_rule(
    kind: MajorOpKind, deadline_ms: i64, extra_wait_ms: Option<i64>, moved: Option<i64>,
) -> bool {
    let end = deadline_ms + if kind is ProvisionSandbox && extra_wait_ms is Some { extra_wait_ms->0 as int } else { 0 };
    match moved {
        Some(moved) => moved == end,
        None => end < i64::MIN || end > i64::MAX,
    }
}

pub open spec fn row_is_provisioning<K>(create: &ProposedCreate<'_, K>) -> bool {
    &&& create.status is Provisioning
    &&& is_named(create.row_id, create.sandbox_id)
    &&& is_named(create.row_owner, create.owner)
    &&& is_named(create.row_status, "provisioning")
}

#[verifier::prophetic]
pub open spec fn create_admitted_rule<K, F: FnOnce(&K, &K) -> bool>(
    create: &ProposedCreate<'_, K>, expected: &K, same_operation: F, admitted: bool,
) -> bool {
    if admitted {
        row_is_provisioning(create) && same_operation.ensures((create.operation, expected), true)
    } else {
        !row_is_provisioning(create) || same_operation.ensures((create.operation, expected), false)
    }
}

pub open spec fn first_image_rule(kind: MajorOpKind, pins: bool) -> bool {
    pins <==> kind is ProvisionSandbox
}

pub open spec fn create_credential_rule(managed: bool, credential: CreateCredential) -> bool {
    credential == if managed { CreateCredential::Guarded } else { CreateCredential::Supplied }
}

pub open spec fn reads_source<S, A>(
    stored: &SuppliedCredential<'_, S, A>, expected: &SuppliedCredential<'_, S, A>,
) -> bool {
    stored.sandbox_id@ == expected.sandbox_id@ && stored.owner@ == expected.owner@
}

#[verifier::prophetic]
pub open spec fn reads_authority<S, A, F: FnOnce(&S, &S) -> bool>(
    stored: &SuppliedCredential<'_, S, A>, expected: &SuppliedCredential<'_, S, A>, same_source: F,
) -> bool {
    reads_source(stored, expected) && same_source.ensures((stored.source, expected.source), true)
}

#[verifier::prophetic]
pub open spec fn supplied_credential_rule<S, A, FS: FnOnce(&S, &S) -> bool, FA: FnOnce(&A, &A) -> bool>(
    stored: &SuppliedCredential<'_, S, A>, expected: &SuppliedCredential<'_, S, A>, same_source: FS, same_authority: FA,
    fits_source: bool, fits_connection: bool, own: bool,
) -> bool {
    if own {
        &&& stored.sandbox_id@ == expected.sandbox_id@ && stored.owner@ == expected.owner@
        &&& same_source.ensures((stored.source, expected.source), true)
        &&& same_authority.ensures((stored.authority, expected.authority), true)
        &&& fits_source && fits_connection
    } else {
        ||| stored.sandbox_id@ != expected.sandbox_id@ || stored.owner@ != expected.owner@
        ||| same_source.ensures((stored.source, expected.source), false)
        ||| same_authority.ensures((stored.authority, expected.authority), false)
        ||| !fits_source || !fits_connection
    }
}

pub open spec fn home_debt_rule<R, N>(
    released: bool, receipt: Option<R>, reservation: Option<N>, kind: MajorOpKind, debt: HomeDebt<R, N>,
) -> bool {
    debt == if released {
        HomeDebt::<R, N>::None
    } else if receipt is Some {
        HomeDebt::<R, N>::Confirmed(receipt->0)
    } else if reservation is Some {
        HomeDebt::<R, N>::Reservation(reservation->0)
    } else if kind is ProvisionSandbox {
        HomeDebt::<R, N>::Dispatched
    } else {
        HomeDebt::<R, N>::Unnamed
    }
}

pub open spec fn home_allocation_rule(
    native: Option<(Option<&str>, &str)>, storage: (&str, &str), allocation: Option<(&str, &str)>,
) -> bool {
    match (native, allocation) {
        (Some((Some(member), sandbox)), Some(allocation)) =>
            allocation.0@ == member@ && allocation.1@ == sandbox@,
        (Some((None, _)), allocation) => allocation is None,
        (None, Some(allocation)) => allocation.0@ == storage.0@ && allocation.1@ == storage.1@,
        _ => false,
    }
}

/// A new cleanup has at most one result, asked only when none was recorded.
#[verifier::prophetic]
pub open spec fn one_new_cleanup<C, F: FnOnce() -> C>(recorded: Option<C>, begin: F) -> bool {
    recorded is None ==> forall|one: C, other: C| #[trigger] begin.ensures((), one) && #[trigger] begin.ensures((), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn reservation_cleanup_rule<C, F: FnOnce() -> C>(recorded: Option<C>, begin: F, cleanup: C) -> bool {
    match recorded {
        Some(recorded) => cleanup == recorded,
        None => begin.ensures((), cleanup),
    }
}

} // verus!
