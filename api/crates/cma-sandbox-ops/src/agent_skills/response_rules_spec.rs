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
    let visible = !public_only || (private matches Some(hidden) && !hidden);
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

pub open spec fn ornn_reply_fields_rule(
    requested: Option<&str>,
    version: &str,
    name: &str,
    digest: &str,
    result: Result<(), OrnnReplyFieldsError>,
) -> bool {
    let canonical_release = crate::skill_rules::literal_ornn_release(version.spec_bytes());
    let literal_pin = requested.is_some()
        && crate::skill_rules::literal_ornn_release(requested.unwrap().spec_bytes());
    let release = canonical_release && (literal_pin ==> requested.unwrap()@ == version@);
    let label = crate::skill_rules::valid_ornn_name(name);
    let raw = digest.spec_bytes();
    let valid_digest = raw.len() == 64
        && forall|i: int| 0 <= i < raw.len() ==> crate::rules::lower_hex(#[trigger] raw[i]);
    match result {
        Err(OrnnReplyFieldsError::Release) => !release,
        Err(OrnnReplyFieldsError::Name) => release && !label,
        Err(OrnnReplyFieldsError::Digest) => release && label && !valid_digest,
        Ok(()) => release && label && valid_digest,
    }
}

}
