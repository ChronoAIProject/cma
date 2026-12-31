verus! {
pub open spec fn quiescence_provider_transient_rule(failure: QuiescenceProviderFailure, result: bool) -> bool {
    result <==> (failure is NativeClaimNotReady
        || failure is RuntimeStartupHold
        || failure is Unavailable
        || failure is RuntimeCapacity
        || failure is TransactionCleanupCapacityExhausted
        || failure is AtCapacity
        || failure is InputAuthorityUnavailable
        || failure is PromptNotWritten
        || failure is RuntimeLedgerHold)
}
}
