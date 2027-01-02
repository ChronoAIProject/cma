use cma_core_store::sandbox_storage::retirement_credential_marker::rules::{
    require_original_issuance, retirement_mint_payload, retirement_mint_predecessor,
    retirement_mint_reads_payload, retirement_mint_retained_value, validate_marker, IssuanceMarker,
};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn linked_issuance_marker(fence: i64, accounted: bool) {
        let observed = validate_marker(IssuanceMarker::Int64(fence), accounted);
        let settled = validate_marker(IssuanceMarker::Int64(6), true);
        let missing_intent = validate_marker(IssuanceMarker::Int64(6), false);
        let wrong_width = validate_marker(IssuanceMarker::Int32(6), true);
        let ghost exact_result =
            ((fence > 0 && !accounted) ==> (observed is MissingOriginalIntent))
            && (settled is Allow)
            && (missing_intent is MissingOriginalIntent)
            && (wrong_width is InvalidFence);
        assert(exact_result); // checks issuance_marker_rule with retirement_credential_marker_client::linked_issuance_marker in retirement_credential_marker::checks_the_bson_width_and_original_retirement_intent
    }

    pub fn linked_issuance_result(fence: i64, accounted: bool) {
        let observed = require_original_issuance(IssuanceMarker::Int64(fence), accounted);
        let zero = require_original_issuance(IssuanceMarker::Int32(0), false);
        let valid = require_original_issuance(IssuanceMarker::Int64(19), true);
        let missing = require_original_issuance(IssuanceMarker::Int64(19), false);
        let width = require_original_issuance(IssuanceMarker::Int32(19), true);
        let ghost exact = ((observed == Ok(())) <==> (fence == 0 || (fence > 0 && accounted)))
            && zero == Ok(()) && valid == Ok(())
            && (missing matches Err(reason)
                && reason@ == "retirement credential issuance fence has no original intent"@)
            && (width matches Err(reason) && reason@ == "invalid retirement credential issuance fence"@);
        assert(exact); // checks issuance_marker_result_rule with retirement_credential_marker_client::linked_issuance_result in retirement_credential_marker::checks_the_bson_width_and_original_retirement_intent
    }

    pub fn check_retirement_mint_retained_value() {
        let stored = retirement_mint_retained_value(Some((false, 53u64)));
        assert(stored == Some(53)); // checks retirement_mint_retained_value_rule as retirement_mint_retained_value with retirement_credential_marker_client::check_retirement_mint_retained_value in retirement_credential_marker::retirement_mint_uses_original_lease_keys_and_preparation
        let null = retirement_mint_retained_value(Some((true, 9u64)));
        let absent = retirement_mint_retained_value(None::<(bool, u64)>);
        assert(null is None && absent is None);
    }

    pub fn check_retirement_mint_predecessor() {
        proof { reveal_strlit("create"); reveal_strlit("foreign"); }
        let prepared = retirement_mint_predecessor(Some(LeaseObservation {
            id: "create", kind: MajorOpKind::ClaimPreparedSandbox, fence: 41,
            owner: "member", until_ms: 500, deadline_ms: 900,
            phase: OpExecPhase::Executing, origin: 17,
        }), "create", 17);
        assert(prepared.write_fence == 41 && prepared.origin_matches); // checks retirement_mint_predecessor_rule as retirement_mint_predecessor with retirement_credential_marker_client::check_retirement_mint_predecessor in retirement_credential_marker::retirement_mint_uses_original_lease_keys_and_preparation
        let provision = retirement_mint_predecessor(Some(LeaseObservation {
            id: "create", kind: MajorOpKind::ProvisionSandbox, fence: 43,
            owner: "member", until_ms: 500, deadline_ms: 900,
            phase: OpExecPhase::Executing, origin: 19,
        }), "create", 17);
        let other_kind = retirement_mint_predecessor(Some(LeaseObservation {
            id: "create", kind: MajorOpKind::ReviveSandbox, fence: 90,
            owner: "member", until_ms: 500, deadline_ms: 900,
            phase: OpExecPhase::Executing, origin: 17,
        }), "create", 17);
        let foreign = retirement_mint_predecessor(Some(LeaseObservation {
            id: "foreign", kind: MajorOpKind::ProvisionSandbox, fence: 91,
            owner: "member", until_ms: 500, deadline_ms: 900,
            phase: OpExecPhase::Executing, origin: 17,
        }), "create", 17);
        let absent = retirement_mint_predecessor(None, "create", 17);
        assert(provision.write_fence == 43 && !provision.origin_matches);
        assert(other_kind.write_fence == 17 && !other_kind.origin_matches);
        assert(foreign.write_fence == 17 && !foreign.origin_matches);
        assert(absent.write_fence == 17 && !absent.origin_matches);
    }

    pub fn check_retirement_mint_reads_payload() {
        proof { reveal_strlit("original"); reveal_strlit("foreign"); }
        let foreign = retirement_mint_reads_payload("original", "foreign");
        assert(!foreign); // checks retirement_mint_reads_payload_rule as retirement_mint_reads_payload with retirement_credential_marker_client::check_retirement_mint_reads_payload in retirement_credential_marker::retirement_mint_uses_original_lease_keys_and_preparation
        let original = retirement_mint_reads_payload("original", "original");
        assert(original);
    }

    pub fn check_retirement_mint_payload() {
        proof { reveal_strlit("original"); reveal_strlit("foreign"); }
        let wrong_origin = retirement_mint_payload(Some("original"), "original", false, true);
        assert(wrong_origin matches Some(prepared) && !prepared); // checks retirement_mint_payload_rule as retirement_mint_payload with retirement_credential_marker_client::check_retirement_mint_payload in retirement_credential_marker::retirement_mint_uses_original_lease_keys_and_preparation
        let prepared = retirement_mint_payload(Some("original"), "original", true, true);
        let missing_document = retirement_mint_payload(Some("original"), "original", true, false);
        let foreign = retirement_mint_payload(Some("foreign"), "original", true, true);
        let missing_key = retirement_mint_payload(None, "original", true, true);
        assert(prepared matches Some(value) && value);
        assert(missing_document matches Some(value) && !value);
        assert(foreign is None && missing_key is None);
    }
}
