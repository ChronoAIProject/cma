verus! {

pub open spec fn credential_issuance_record_rule(record: IssuanceRecord, usable: bool) -> bool {
    let identified = match record.evidence {
        IssuanceEvidence::Prepared { provider, request } => provider && request,
        IssuanceEvidence::LegacyUnobserved => record.state == IssuanceState::Unknown && record.granted_at_ms is None,
    };
    usable == (record.operation_valid
        && 0 < record.generation
        && record.holder_named
        && 0 < record.fence
        && identified
        && record.granted_at_ms != Some(0u64)
        && record.created_valid
        && record.next_check_valid)
}

pub open spec fn credential_issuance_row_rule(schema: Option<i64>, id: Option<&str>, sandbox: &str, matches: bool) -> bool {
    matches == (schema == Some(1i64) && id is Some && id->Some_0@ == sandbox@)
}

pub open spec fn credential_issuance_presence_rule(stored: bool, marked: Option<bool>, presence: IssuancePresence) -> bool {
    &&& (presence == IssuancePresence::Stored <==> stored)
    &&& (presence == IssuancePresence::CheckMarker <==> !stored && marked is None)
    &&& (presence == IssuancePresence::NeverIssued <==> !stored && marked == Some(false))
    &&& (presence == IssuancePresence::Lost <==> !stored && marked == Some(true))
}

pub open spec fn credential_issuance_receipt_rule(state: IssuanceState, request_matches: Option<bool>, accepted: bool) -> bool {
    accepted == (state == IssuanceState::Unknown && request_matches == Some(true))
}

pub open spec fn legacy_issuance_promotion_rule(work: LegacyIssuancePromotion, promoted: bool) -> bool {
    promoted == (!work.had_protocol && work.has_protocol && work.managed && (work.leased || 0 < work.attempts))
}

pub open spec fn legacy_issuance_lineage_rule(sandbox: &str, owner: &str, other_sandbox: &str, other_owner: &str, same: bool) -> bool {
    same == (sandbox@ == other_sandbox@ && owner@ == other_owner@)
}

pub open spec fn legacy_issuance_text(value: Option<&str>, expected: Seq<char>) -> bool {
    value is Some && value->Some_0@ == expected
}

pub open spec fn legacy_issuance_mint_rule(
    step: Option<&str>, purpose: Option<&str>, phase: Option<&str>, needs_credential: bool, possible: bool,
) -> bool {
    let minted = legacy_issuance_text(step, "mint_initial_credential"@) || legacy_issuance_text(step, "mint_rotated_credential"@);
    let delivered = legacy_issuance_text(step, "run_lifecycle_operation"@)
        && needs_credential
        && (legacy_issuance_text(purpose, "revive"@) || legacy_issuance_text(purpose, "image_rotation"@))
        && legacy_issuance_text(phase, "credential_delivery"@);
    possible == (minted || delivered)
}

pub open spec fn legacy_issuance_marker_rule(matched: u64, marked: bool) -> bool {
    marked == (matched == 1)
}

}
