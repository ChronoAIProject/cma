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

/// An unreleased Home with a receipt and without a request is compared with the authority.
pub open spec fn detached_home_is_kept<M, R>(request: Option<M>, home: Option<DetachedRollbackHome<R>>) -> bool {
    request is None && (home matches Some(failed)
        && !failed.released && !failed.has_native_pool && failed.receipt is Some)
}

/// The authority is compared first. The receipt is compared only after a match. Each comparison has at most one answer.
#[verifier::prophetic]
pub open spec fn one_detached_comparison<A, M, R, F: FnOnce(A, A) -> bool, G: FnOnce(R, R) -> bool>(
    stored: A, expected: A, request: Option<M>, home: Option<DetachedRollbackHome<R>>, receipt: R,
    same_authority: F, same_receipt: G,
) -> bool {
    detached_home_is_kept(request, home) ==> {
        &&& same_authority.requires((stored, expected)) && one_comparison(same_authority, stored, expected)
        &&& same_authority.ensures((stored, expected), true) ==>
            same_receipt.requires(((home->0).receipt->0, receipt)) && one_comparison(same_receipt, (home->0).receipt->0, receipt)
    }
}

#[verifier::prophetic]
pub open spec fn detached_rollback_rule<A, M, R, F: FnOnce(A, A) -> bool, G: FnOnce(R, R) -> bool>(
    stored: A, expected: A, request: Option<M>, home: Option<DetachedRollbackHome<R>>, receipt: R,
    same_authority: F, same_receipt: G, matches: bool,
) -> bool {
    if matches {
        &&& detached_home_is_kept(request, home)
        &&& same_authority.ensures((stored, expected), true)
        &&& same_receipt.ensures(((home->0).receipt->0, receipt), true)
    } else {
        ||| !detached_home_is_kept(request, home)
        ||| same_authority.ensures((stored, expected), false)
        ||| same_receipt.ensures(((home->0).receipt->0, receipt), false)
    }
}

/// Only a recorded answer is compared with a held receipt. The comparison has at most one answer.
#[verifier::prophetic]
pub open spec fn one_receipt_comparison<A, R, F: FnOnce(A, R) -> bool>(
    original: Option<HomeDispatch<A>>, receipt: Option<R>, same_receipt: F,
) -> bool {
    match (original, receipt) {
        (Some(HomeDispatch::Accepted(answer)), Some(held)) => same_receipt.requires((answer, held))
            && !(same_receipt.ensures((answer, held), true) && same_receipt.ensures((answer, held), false)),
        _ => true,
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

/// Only the marker of a pending Home is compared with the expected forms of its request.
#[verifier::prophetic]
pub open spec fn one_rollback_marker<D, F: Fn(D, D) -> bool>(
    custody: RollbackHomeCustody, observed: StoredDocument<D>, expected: Option<(D, D)>, same: F,
) -> bool {
    match (custody, observed, expected) {
        (RollbackHomeCustody::Unbound { pending: true }, StoredDocument::Document(marker), Some((plain, single))) =>
            one_marker_form(Some(marker), plain, single, same),
        _ => true,
    }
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

pub open spec fn settled_rollback_rule(state: CreateRollbackState, settled: Option<Confirmed<()>>) -> bool {
    &&& state is Continue <==> settled is None
    &&& state is Superseded ==> settled == Some(Confirmed::<()>::Superseded)
    &&& state is StaleFence ==> settled == Some(Confirmed::<()>::StaleFence)
    &&& state is Replayed ==> settled == Some(Confirmed::Replayed(()))
}

} // verus!

verus! {
pub open spec fn held_document_rule<D>(stored: StoredDocument<D>, held: Option<D>) -> bool {
    match stored {
        StoredDocument::Document(document) => held == Some(document),
        _ => held is None,
    }
}
}
