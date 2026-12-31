verus! {

use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn lowercase_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn bearer_token_byte(byte: u8) -> bool {
    !(byte <= 32 || byte == 127)
}

pub open spec fn malformed_bearer(error: StoreError) -> bool {
    crate::fencing::malformed_record_error(error, "API bearer custody identity is invalid")
}

pub open spec fn bearer_field_projection_rule(
    issuer: &str, subject: &str, credential: &[u8], token: &[u8],
    expiry: Option<(u64, u32)>, fields: BearerCustodyFields,
) -> bool {
    &&& fields.issuer_has_text == cma_types::resource_access::has_non_whitespace(issuer@)
    &&& fields.issuer_len == issuer.spec_bytes().len()
    &&& fields.subject_has_text == cma_types::resource_access::has_non_whitespace(subject@)
    &&& fields.subject_len == subject.spec_bytes().len()
    &&& fields.credential@ == credential@
    &&& fields.token@ == token@
    &&& fields.expiry == expiry
}

pub open spec fn bearer_clock_observation_rule<E>(
    observed: Option<Result<(u64, u32), E>>,
    result: Result<Option<(u64, u32)>, StoreError>,
) -> bool {
    match result {
        Ok(None) => observed is None,
        Ok(Some(expiry)) => observed == Some(Ok(expiry)),
        Err(error) => (observed matches Some(value) && value is Err) && malformed_bearer(error),
    }
}

pub open spec fn bearer_fields_valid(fields: &BearerCustodyFields) -> bool {
    let credential = fields.credential@;
    let token = fields.token@;
    fields.issuer_has_text && fields.issuer_len <= 2048
        && fields.subject_has_text && fields.subject_len <= 256
        && credential.len() == 64
        && (forall |i: int| 0 <= i < credential.len() ==> lowercase_hex(#[trigger] credential[i]))
        && 1 <= token.len() <= 65_536
        && (forall |i: int| 0 <= i < token.len() ==> bearer_token_byte(#[trigger] token[i]))
        && match fields.expiry {
            None => true,
            Some((seconds, nanos)) => 1 <= seconds <= 9_223_372_036_854_775 && nanos == 0,
        }
}

pub open spec fn bearer_fields_rule(fields: &BearerCustodyFields, result: Result<(), StoreError>) -> bool {
    match result {
        Ok(()) => bearer_fields_valid(fields),
        Err(error) => !bearer_fields_valid(fields) && malformed_bearer(error),
    }
}

pub open spec fn custody_identity_rule(stored: &[u8; 32], expected: &[u8; 32], result: bool) -> bool {
    result == (stored@ =~= expected@)
}

pub open spec fn proxy_grant_fields_rule(
    issuer: &str, service: &str, assertion: &str, subject: &str, incarnation: &str, allowed: bool,
) -> bool {
    allowed == (1 <= issuer.spec_bytes().len() <= 2048
        && 1 <= service.spec_bytes().len() <= 256
        && 1 <= assertion.spec_bytes().len() <= 256
        && 1 <= subject.spec_bytes().len() <= 256
        && 1 <= incarnation.spec_bytes().len() <= 256)
}

}
