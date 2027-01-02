verus! {

pub open spec fn rollback_authority_rule<D, A>(
    stored: StoredDocument<D>, expected: Option<A>, route: Option<AuthorityRoute<D, A>>,
) -> bool {
    match route {
        Some(AuthorityRoute::Ordinary) => stored is Missing && expected is None,
        Some(AuthorityRoute::Compare { stored: read, expected: held }) =>
            stored == StoredDocument::Document(read) && expected == Some(held),
        None => stored is Other || (stored is Document) != (expected is Some),
    }
}

#[verifier::prophetic]
pub open spec fn detached_rollback_rule<A, M, R, F: FnOnce(A, A) -> bool, G: FnOnce(R, R) -> bool>(
    stored: A, expected: A, request: Option<M>, home: Option<DetachedRollbackHome<R>>, receipt: R,
    same_authority: F, same_receipt: G, matches: bool,
) -> bool {
    let kept = request is None && (home matches Some(failed)
        && !failed.released && !failed.has_native_pool && failed.receipt is Some);
    if matches {
        &&& kept
        &&& same_authority.ensures((stored, expected), true)
        &&& same_receipt.ensures(((home->0).receipt->0, receipt), true)
    } else {
        ||| !kept
        ||| same_authority.ensures((stored, expected), false)
        ||| same_receipt.ensures(((home->0).receipt->0, receipt), false)
    }
}

#[verifier::prophetic]
pub open spec fn rollback_original_rule<A, R, F: FnOnce(A, R) -> bool>(
    original: Option<HomeDispatch<A>>, receipt: Option<R>, same_receipt: F, matches: bool,
) -> bool {
    match original {
        Some(HomeDispatch::Observe) => matches,
        Some(HomeDispatch::Accepted(answer)) => match receipt {
            Some(held) => same_receipt.ensures((answer, held), matches),
            None => !matches,
        },
        _ => matches == (receipt is Some),
    }
}

pub open spec fn rollback_reads_original_rule(kind: MajorOpKind, custody: RollbackHomeCustody, reads: bool) -> bool {
    reads <==> kind is ProvisionSandbox && custody == (RollbackHomeCustody::Unbound { pending: true })
}

pub open spec fn rollback_custody_rule(
    home: Option<StoredHome>, failed_released: Option<bool>, custody: RollbackHomeCustody,
) -> bool {
    &&& (custody is Missing) == (home is None)
    &&& (custody is Bound) == (home matches Some(stored)
        && (stored.released || stored.has_receipt || stored.has_native_pool))
    &&& custody matches RollbackHomeCustody::Unbound { pending } ==> pending == (failed_released == Some(false))
}

#[verifier::prophetic]
pub open spec fn rollback_marker_rule<D, F: Fn(D, D) -> bool>(
    custody: RollbackHomeCustody, observed: StoredDocument<D>, expected: Option<(D, D)>, same: F, matches: bool,
) -> bool {
    match custody {
        RollbackHomeCustody::Bound => matches,
        RollbackHomeCustody::Unbound { pending: true } => match (observed, expected) {
            (StoredDocument::Document(marker), Some((plain, single))) => if matches {
                same.ensures((marker, plain), true) || same.ensures((marker, single), true)
            } else {
                same.ensures((marker, plain), false) && same.ensures((marker, single), false)
            },
            _ => !matches,
        },
        _ => matches == (observed is Missing),
    }
}

} // verus!
