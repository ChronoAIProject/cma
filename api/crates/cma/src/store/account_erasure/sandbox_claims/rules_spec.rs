verus! {

/// The ledger has exactly one answer, also as an error. After a free ledger the archive has one too.
#[verifier::prophetic]
pub open spec fn row_is_readable<E, L: FnOnce() -> Result<bool, E>, A: FnOnce() -> bool>(
    ledger: L, archive: A,
) -> bool {
    &&& ledger.requires(())
    &&& forall|one: Result<bool, E>, two: Result<bool, E>| #[trigger] ledger.ensures((), one)
        && #[trigger] ledger.ensures((), two) ==> one == two
    &&& ledger.ensures((), Ok(false)) ==> {
        &&& archive.requires(())
        &&& forall|one: bool, two: bool| #[trigger] archive.ensures((), one)
            && #[trigger] archive.ensures((), two) ==> one == two
    }
}

#[verifier::prophetic]
pub open spec fn erasure_row_hold_rule<E, L: FnOnce() -> Result<bool, E>, A: FnOnce() -> bool>(
    ledger: L, archive: A, held: Result<bool, E>,
) -> bool {
    match held {
        Ok(true) => ledger.ensures((), Ok(true))
            || ledger.ensures((), Ok(false)) && archive.ensures((), true),
        Ok(false) => ledger.ensures((), Ok(false)) && archive.ensures((), false),
        Err(error) => ledger.ensures((), Err(error)),
    }
}

pub open spec fn erasure_claim_row_rule(
    row_holds: bool, allocations: Option<bool>, action: ClaimRowAction,
) -> bool {
    &&& (action is Claim) == (!row_holds && allocations == Some(false))
    &&& (action is ReadAllocations) == (!row_holds && allocations is None)
    &&& (action is Hold) == (row_holds || allocations == Some(true))
}

}
