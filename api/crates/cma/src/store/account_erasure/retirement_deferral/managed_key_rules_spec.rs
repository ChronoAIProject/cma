use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn erasure_managed_revocation_key_rule(
    prepared: Option<(&str, &str)>, key: &str, admitted: Option<(&str, &str, &str)>,
) -> bool {
    let provided = seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
    let eligible = cma_auth::rules::provider_key_id_rule(key.spec_bytes())
        && !provided.is_prefix_of(key.spec_bytes());
    match prepared {
        None => admitted is None,
        Some((issuer, request)) => {
            &&& (admitted is Some) == eligible
            &&& match admitted {
                None => true,
                Some((kept_issuer, kept_request, kept_key)) => {
                    kept_issuer@ == issuer@ && kept_request@ == request@ && kept_key@ == key@
                }
            }
        }
    }
}

}
