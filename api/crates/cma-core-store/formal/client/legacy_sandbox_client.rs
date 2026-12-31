use cma_core_store::legacy_sandbox::rules::{ordinary, CredentialMarkers};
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
}
