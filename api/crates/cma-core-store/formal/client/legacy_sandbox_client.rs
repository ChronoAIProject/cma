use cma_core_store::legacy_sandbox::rules::{ordinary, ordinary_retention_result, ordinary_sandbox_lookup, CredentialMarkers};
use vstd::prelude::*;

verus! {
    fn credentials(requested: &str, stored: &str, markers: CredentialMarkers) {
        let clean = CredentialMarkers { renewal: false, lifecycle: false, mint: false };
        let allowed = ordinary("sandbox-a", "sandbox-a", clean);
        assert(allowed); // checks ordinary_credential_rule with legacy_sandbox_client::credentials in legacy_sandbox::ordinary_credentials_require_exact_identity_and_no_channel_keys
        proof! { reveal_strlit("sandbox-a"); reveal_strlit("sandbox-b"); }
        let foreign = ordinary("sandbox-a", "sandbox-b", clean);
        assert(!foreign);
        let retained = ordinary("sandbox-a", "sandbox-a", CredentialMarkers { mint: true, ..clean });
        assert(!retained);
        let observed = ordinary(requested, stored, markers);
        assert(observed ==> requested@ == stored@ && !markers.renewal && !markers.lifecycle && !markers.mint);
        assert(requested@ == stored@ && !markers.renewal && !markers.lifecycle && !markers.mint ==> observed);
    }

    fn credentials_lookup(sandbox: &str) {
        proof! { reveal_strlit("_id"); reveal_strlit("sbx_requested"); }
        let query = ordinary_sandbox_lookup("sbx_requested");
        assert(query.0@ == "_id"@); // checks ordinary_sandbox_lookup_rule with legacy_sandbox_client::credentials_lookup in legacy_sandbox::ordinary_lookup_uses_the_exact_sandbox_id
        assert(query.1@ == "sbx_requested"@);
        let actual = ordinary_sandbox_lookup(sandbox);
        assert(actual.0@ == "_id"@ && actual.1@ == sandbox@);
    }

    fn credentials_retention(result: &Result<bool, u8>) {
        let refused = ordinary_retention_result(&Ok::<bool, u8>(true));
        assert(!refused); // checks ordinary_retention_result_rule with legacy_sandbox_client::credentials_retention in legacy_sandbox::ordinary_credential_retention_refuses_retained_or_failed_lookup
        let failed = ordinary_retention_result(&Err::<bool, u8>(7));
        assert(!failed);
        let allowed = ordinary_retention_result(&Ok::<bool, u8>(false));
        assert(allowed);
        let actual = ordinary_retention_result(result);
        assert(actual == matches!(*result, Ok(false)));
    }
}
