verus! {
    pub open spec fn ordinary_credential_rule(
        requested: &str, stored: &str, markers: CredentialMarkers, result: bool,
    ) -> bool {
        result <==> (stored@ == requested@ && !markers.renewal && !markers.lifecycle && !markers.mint)
    }
}
