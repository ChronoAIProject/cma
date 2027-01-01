verus! {

pub open spec fn ornn_envelope_rule<T>(
    has_error: bool,
    data: Option<T>,
    result: Result<T, OrnnEnvelopeError>,
) -> bool {
    match result {
        Err(OrnnEnvelopeError::ErrorPresent) => has_error,
        Err(OrnnEnvelopeError::DataMissing) => !has_error && data is None,
        Ok(value) => !has_error && data == Some(value),
    }
}

pub open spec fn ornn_material_authority_rule(
    public_only: bool,
    private: Option<bool>,
    expected: &str,
    actual: &str,
    result: Result<(), OrnnMaterialError>,
) -> bool {
    let visible = !public_only || private == Some(false);
    let exact = expected@ == actual@;
    match result {
        Err(OrnnMaterialError::PublicVisibilityRequired) => !visible,
        Err(OrnnMaterialError::IdentityChanged) => visible && !exact,
        Ok(()) => visible && exact,
    }
}

}

use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn ornn_response_release_rule(requested: Option<&str>, observed: &str, result: bool) -> bool {
    result <==> (crate::skill_rules::literal_ornn_release(observed.spec_bytes())
        && (requested.is_some() && crate::skill_rules::literal_ornn_release(requested.unwrap().spec_bytes())
            ==> requested.unwrap()@ == observed@))
}

}
