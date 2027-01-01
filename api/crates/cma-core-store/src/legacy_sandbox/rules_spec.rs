verus! {
    pub open spec fn ordinary_credential_rule(
        requested: &str, stored: &str, markers: CredentialMarkers, result: bool,
    ) -> bool {
        result <==> (stored@ == requested@ && !markers.renewal && !markers.lifecycle && !markers.mint)
    }

    pub open spec fn ordinary_sandbox_lookup_rule(sandbox: &str, query: (&str, &str)) -> bool {
        query.0@ == "_id"@ && query.1@ == sandbox@
    }

    pub open spec fn ordinary_retention_result_rule<E>(result: &Result<bool, E>, allowed: bool) -> bool {
        (match *result {
            Ok(retained) => !retained,
            Err(_) => false,
        }) <==> allowed
    }

    pub open spec fn ordinary_credential_requirement_rule(
        ordinary: bool, result: Result<(), &'static str>,
    ) -> bool {
        &&& result is Ok <==> ordinary
        &&& result is Err ==> result->Err_0@ ==
            "credential effects require the original Sandbox allocation and renewable human authority"@
    }

    pub open spec fn ordinary_observed_row_rule<T, E>(
        observed: Result<Option<T>, E>, row: Option<T>,
    ) -> bool {
        &&& (row is Some) <==> (observed is Ok && observed->Ok_0 is Some)
        &&& (row is Some) ==> observed == Ok(row)
    }

    pub open spec fn ordinary_decoded_row_rule<T, E>(
        decoded: Result<T, E>, row: Option<T>,
    ) -> bool {
        &&& (row is Some) <==> (decoded is Ok)
        &&& (row is Some) ==> decoded == Ok(row->Some_0)
    }
}
