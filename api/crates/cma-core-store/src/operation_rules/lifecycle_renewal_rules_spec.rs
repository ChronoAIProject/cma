verus! {

pub open spec fn renewal_readback_rule<T, E>(
    commit: RenewalCommit,
    confirmed: &[T],
    unclear: E,
    result: Result<(), E>,
) -> bool {
    let unresolved = commit is Unknown && confirmed@.len() == 0;
    (result == Err(unclear) <==> unresolved)
        && (result is Ok <==> !unresolved)
}

} // verus!
