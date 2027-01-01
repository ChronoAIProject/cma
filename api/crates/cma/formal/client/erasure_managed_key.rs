use cma::store::account_erasure::retirement_deferral::managed_key_rules::managed_revocation_key;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn the_prepared_issuer_and_request_authorize_only_a_managed_key(
    key: &str, reserved: &str, malformed: &str, empty: &str,
)
    requires
        key.spec_bytes() == seq![b'a'],
        reserved.spec_bytes() == seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-', b'x'],
        malformed.spec_bytes() == seq![b'/'],
        empty.spec_bytes() == Seq::<u8>::empty(),
{
    let prepared = Some(("issuer", "request"));
    let accepted = managed_revocation_key(prepared, key);
    let legacy = managed_revocation_key(None, key);
    let provided = managed_revocation_key(prepared, reserved);
    let invalid = managed_revocation_key(prepared, malformed);
    let missing = managed_revocation_key(prepared, empty);
    let ghost exact = accepted matches Some((issuer, request, accepted_key))
        && issuer@ == "issuer"@ && request@ == "request"@ && accepted_key@ == key@;
    proof {
        reveal(cma_auth::rules::provider_key_id_rule);
        reveal(cma_auth::rules::identifier_bytes_rule);
        reveal(cma_auth::rules::identifier_byte_rule);
        assert(forall |i: int| 0 <= i < key.spec_bytes().len() ==> key.spec_bytes()[i] == b'a');
        assert(cma_auth::rules::provider_key_id_rule(key.spec_bytes()));
        assert(!cma_auth::rules::provider_key_id_rule(malformed.spec_bytes())) by {
            if cma_auth::rules::identifier_bytes_rule(malformed.spec_bytes()) {
                assert(cma_auth::rules::identifier_byte_rule(malformed.spec_bytes()[0]));
            }
        }
        assert(!cma_auth::rules::provider_key_id_rule(empty.spec_bytes()));
        assert(seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'].is_prefix_of(reserved.spec_bytes()));
        assert(!seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'].is_prefix_of(key.spec_bytes()));
    }
    assert(exact && legacy is None && provided is None && invalid is None && missing is None); // checks erasure_managed_revocation_key_rule with the_prepared_issuer_and_request_authorize_only_a_managed_key in store::account_erasure::retirement_deferral::managed_key_rules_tests::a_prepared_identity_admits_only_managed_provider_keys
}

}
