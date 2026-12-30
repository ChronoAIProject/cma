verus! {

pub open spec fn owner_credential_result<T, E>(
    lookup: Result<Option<T>, E>, result: Result<T, OwnerCredentialRefusal>,
) -> bool {
    &&& lookup is Ok ==> match lookup->Ok_0 {
        Some(credential) => result == Ok(credential),
        None => result == Err(OwnerCredentialRefusal::Missing),
    }
    &&& lookup is Err ==> result == Err(OwnerCredentialRefusal::Unavailable("visitor credential lookup failed"))
}
}
