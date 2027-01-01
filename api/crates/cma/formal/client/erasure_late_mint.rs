use cma::store::account_erasure::retirement_deferral::late_mint_rules::{
    late_mint_connection, late_mint_issuance, late_mint_reference, late_mint_sandbox_matches,
    late_mint_target_matches, payable_mint_next, LateMintIssuanceState, LateMintSandbox,
    MintConnection, MintReference, MintTarget, PayableMintAuthority, PayableMintNext,
};
use vstd::prelude::*;

verus! {

fn the_retirement_custody_must_match_the_late_issuance() {
    let exact = LateMintSandbox {
        status: "retiring", sandbox: "sandbox-a", owner: "owner-a", managed: true, issuance_fence: Some(1),
    };
    let allowed = late_mint_sandbox_matches(exact, "sandbox-a", "owner-a");
    let foreign = LateMintSandbox {
        status: "retiring", sandbox: "sandbox-a", owner: "owner-b", managed: true, issuance_fence: Some(1),
    };
    let foreign = late_mint_sandbox_matches(foreign, "sandbox-a", "owner-a");
    let unfenced = LateMintSandbox {
        status: "retiring", sandbox: "sandbox-a", owner: "owner-a", managed: true, issuance_fence: Some(0),
    };
    let unfenced = late_mint_sandbox_matches(unfenced, "sandbox-a", "owner-a");
    let retired = LateMintSandbox {
        status: "retired", sandbox: "sandbox-a", owner: "owner-a", managed: true, issuance_fence: Some(1),
    };
    let retired = late_mint_sandbox_matches(retired, "sandbox-a", "owner-a");
    let active = LateMintSandbox {
        status: "active", sandbox: "sandbox-a", owner: "owner-a", managed: true, issuance_fence: Some(1),
    };
    let active = late_mint_sandbox_matches(active, "sandbox-a", "owner-a");
    assert(allowed && retired && !active && !foreign && !unfenced); // checks erasure_late_mint_sandbox_rule with the_retirement_custody_must_match_the_late_issuance in store::account_erasure::retirement_deferral::late_mint_rules_tests::late_mint_requires_the_exact_managed_and_fenced_sandbox
}

fn a_supplied_connection_cannot_replace_sealed_custody() {
    let none = late_mint_connection(None, None);
    let sealed = late_mint_connection(Some("a"), None);
    let supplied = late_mint_connection(None, Some("b"));
    let same = late_mint_connection(Some("a"), Some("a"));
    let foreign = late_mint_connection(Some("a"), Some("b"));
    let ghost same_seal = same matches MintConnection::Continue(Some(value)) && value@ == "a"@;
    let ghost kept_seal = sealed matches MintConnection::Continue(Some(value)) && value@ == "a"@;
    let ghost used_hint = supplied matches MintConnection::Continue(Some(value)) && value@ == "b"@;
    assert((none matches MintConnection::Continue(None)) && kept_seal && used_hint && same_seal && foreign is Refuse); // checks erasure_late_mint_connection_rule with a_supplied_connection_cannot_replace_sealed_custody in store::account_erasure::retirement_deferral::late_mint_rules_tests::a_late_mint_uses_the_sealed_connection_when_present
}


fn only_an_unknown_prepared_issuance_releases_its_exact_identity() {
    let prepared = Some(("provider", "request"));
    let admitted = late_mint_issuance(LateMintIssuanceState::Unknown, prepared);
    let accepted = late_mint_issuance(LateMintIssuanceState::Accepted, prepared);
    let legacy = late_mint_issuance(LateMintIssuanceState::Unknown, None);
    let ghost exact = admitted matches Some((provider, request))
        && provider@ == "provider"@ && request@ == "request"@;
    assert(exact && accepted is None && legacy is None); // checks erasure_late_mint_issuance_rule with only_an_unknown_prepared_issuance_releases_its_exact_identity in store::account_erasure::retirement_deferral::late_mint_rules_tests::late_mint_requires_an_unknown_prepared_issuance
}


fn a_wrong_kind_precedes_an_out_of_range_fence() {
    let wrong = late_mint_reference(false, u64::MAX);
    let overflow = late_mint_reference(true, i64::MAX as u64 + 1);
    let limit = late_mint_reference(true, i64::MAX as u64);
    let ghost exact = limit matches MintReference::ReadDebt(fence) && fence == i64::MAX;
    assert(wrong is WrongKind && overflow is FenceOutOfRange && exact); // checks erasure_late_mint_reference_rule with a_wrong_kind_precedes_an_out_of_range_fence in store::account_erasure::retirement_deferral::late_mint_rules_tests::late_mint_checks_the_kind_before_the_exact_fence
}

fn a_target_requires_every_exact_identity_field() {
    let expected = MintTarget { operation: "operation", provider: "provider", request: "request" };
    let exact = late_mint_target_matches(Some(MintTarget {
        operation: "operation", provider: "provider", request: "request",
    }), &expected);
    let foreign_operation = late_mint_target_matches(Some(MintTarget {
        operation: "foreign", provider: "provider", request: "request",
    }), &expected);
    let foreign_provider = late_mint_target_matches(Some(MintTarget {
        operation: "operation", provider: "foreign", request: "request",
    }), &expected);
    let foreign_request = late_mint_target_matches(Some(MintTarget {
        operation: "operation", provider: "provider", request: "foreign",
    }), &expected);
    let missing = late_mint_target_matches(None, &expected);
    assert(exact && !foreign_operation && !foreign_provider && !foreign_request && !missing); // checks erasure_late_mint_target_rule with a_target_requires_every_exact_identity_field in store::account_erasure::retirement_deferral::late_mint_rules_tests::late_mint_authority_binds_all_three_target_fields
}

fn an_unpayable_reference_never_releases_its_connection() {
    let skip = payable_mint_next::<u32>(false, None);
    let unrelated = payable_mint_next(false, Some(PayableMintAuthority::Bound(Some(23u32))));
    let read = payable_mint_next::<u32>(true, None);
    let legacy = payable_mint_next::<u32>(true, Some(PayableMintAuthority::Legacy));
    let stored = payable_mint_next(true, Some(PayableMintAuthority::Bound(Some(23u32))));
    let no_route = payable_mint_next::<u32>(true, Some(PayableMintAuthority::Bound(None)));
    let missing = payable_mint_next::<u32>(true, Some(PayableMintAuthority::MissingTarget));
    let ghost chosen = stored matches PayableMintNext::Use(Some(connection)) && connection == 23;
    let ghost legacy_absent = legacy matches PayableMintNext::Use(None);
    let ghost route_absent = no_route matches PayableMintNext::Use(None);
    assert(skip is NextReference && unrelated is NextReference && read is ReadAuthority && legacy_absent && chosen && route_absent && missing is MissingTarget); // checks erasure_payable_mint_next_rule with an_unpayable_reference_never_releases_its_connection in store::account_erasure::retirement_deferral::late_mint_rules_tests::only_a_payable_mint_reads_or_uses_authority
}

}
