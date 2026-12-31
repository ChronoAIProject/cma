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
}
