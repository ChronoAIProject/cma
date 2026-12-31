verus! {
pub open spec fn ordinary_credential_effect_rule<T, E>(
    provenance: Result<(), E>, effect: T, result: Result<T, E>,
) -> bool {
    &&& (result is Ok) <==> (provenance is Ok)
    &&& (provenance is Ok) ==> result == Ok(effect)
    &&& match provenance {
        Ok(()) => true,
        Err(reason) => result == Err(reason),
    }
}
}
