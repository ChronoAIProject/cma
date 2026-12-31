verus! {

pub open spec fn claim_control_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || (127 <= code && code < 160)
}

pub open spec fn outbox_claim_member_rule(member: &str, valid: bool) -> bool {
    let qualified = (exists|index: int| 0 <= index < member@.len() && !(#[trigger] member@[index]).is_whitespace())
        && !(exists|index: int| 0 <= index < member@.len() && claim_control_scalar(#[trigger] member@[index]));
    valid <==> qualified
}

pub open spec fn positive_revision(field: StoredField<i64>, revision: Option<u64>) -> bool {
    match (field, revision) {
        (StoredField::Value(raw), Some(value)) => raw > 0 && raw as int == value as int,
        (StoredField::Value(raw), None) => raw <= 0,
        (_, None) => true,
        (_, Some(_)) => false,
    }
}

pub open spec fn stored_claim_metadata_rule(
    revision_field: StoredField<i64>, claim: StoredClaim<'_>, metadata: ClaimMetadata,
) -> bool {
    &&& positive_revision(revision_field, metadata.revision)
    &&& match claim {
        StoredClaim::Missing => metadata.valid <==> (revision_field is Missing || metadata.revision is Some),
        StoredClaim::Malformed => !metadata.valid,
        StoredClaim::Document { member, expires_at_ms, invalid_metadata } =>
            exists|member_valid: bool| optional_claim_member(member, member_valid)
                && (metadata.valid <==> (metadata.revision is Some && expires_at_ms is Some
                    && member_valid
                    && (invalid_metadata is Missing || invalid_metadata == StoredField::Value(false)))),
    }
}

pub open spec fn optional_claim_member(member: Option<&str>, valid: bool) -> bool {
    match member {
        Some(member) => outbox_claim_member_rule(member, valid),
        None => !valid,
    }
}

pub open spec fn stored_attempts_rule(
    field: StoredField<i64>, attempts: Result<u64, StoredAttemptsError>,
) -> bool {
    match (field, attempts) {
        (StoredField::Value(raw), Ok(value)) => raw as int == value as int,
        (StoredField::Value(raw), Err(StoredAttemptsError::Negative)) => raw < 0,
        (StoredField::Missing | StoredField::Invalid, Err(StoredAttemptsError::IntegerRequired)) => true,
        _ => false,
    }
}

}
