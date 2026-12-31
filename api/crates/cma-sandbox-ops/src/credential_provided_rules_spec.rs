verus! {
pub open spec fn supplied_replay_matches_rule(
    expected: SuppliedIdentity<'_>, observed: SuppliedIdentity<'_>, result: bool,
) -> bool {
    result <==> (
        expected.supplied_hash.is_some() && observed.supplied_hash.is_some()
        && (expected.sandbox@, expected.owner@, expected.supplied_hash.unwrap()@, expected.grant_fingerprint@, expected.bearer@)
            == (observed.sandbox@, observed.owner@, observed.supplied_hash.unwrap()@, observed.grant_fingerprint@, observed.bearer@)
    )
}

pub open spec fn supplied_insert_rule(
    result: Result<(), CredentialCustodyError>, route: SuppliedInsert,
) -> bool {
    &&& (route is Stored) <==> (result is Ok)
    &&& (route is Readback) <==> (result is Err && result.unwrap_err() is Duplicate)
}

pub open spec fn supplied_readback_rule<T>(
    result: Result<Option<T>, CredentialCustodyError>, route: SuppliedReadback<T>,
) -> bool {
    &&& (route is Missing) <==> (result is Ok && result.unwrap().is_none())
    &&& (route is Unavailable) <==> (result is Err)
    &&& match route {
        SuppliedReadback::Present(material) => result == Ok(Some(material)),
        _ => true,
    }
}

pub open spec fn require_material_input_rule<T, E>(
    observed: Option<T>, missing: E, result: Result<T, E>,
) -> bool {
    &&& (result is Err) <==> observed.is_none()
    &&& observed.is_none() ==> result == Err(missing)
    &&& match observed {
        Some(value) => result == Ok(value),
        None => true,
    }
}
}
