use cma::store::account_erasure::provider_custody_rules::*;
use vstd::prelude::*;

verus! {

fn issuance_majority_observation_needs_both_scalar_fields() {
    let exact = issuance_aggregate_matches(Some("owner"), Some(7), "owner", 7);
    let owner_missing = issuance_aggregate_matches(None, Some(7), "owner", 7);
    let revision_missing = issuance_aggregate_matches(Some("owner"), None, "owner", 7);
    let foreign = issuance_aggregate_matches(Some("other"), Some(7), "owner", 7);
    let stale = issuance_aggregate_matches(Some("owner"), Some(6), "owner", 7);
    assert(exact && !owner_missing && !revision_missing && !foreign && !stale); // checks issuance_aggregate_rule with issuance_majority_observation_needs_both_scalar_fields in store::account_erasure::executor::providers::tests::retained_issuance_requires_the_exact_sandbox_aggregate
}

fn issuance_fence_refuses_bad_shape_and_negative_values() {
    let absent = issuance_fence(None);
    let zero = issuance_fence(Some(Ok(0)));
    let positive = issuance_fence(Some(Ok(1)));
    let negative = issuance_fence(Some(Ok(-1)));
    let invalid = issuance_fence(Some(Err(())));
    assert(absent == Some(false) && zero == Some(false) && positive == Some(true) && negative.is_none() && invalid.is_none()); // checks issuance_fence_rule with issuance_fence_refuses_bad_shape_and_negative_values in store::account_erasure::executor::providers::tests::issuance_custody_distinguishes_absent_damaged_and_foreign_evidence
}

fn retained_mint_needs_the_exact_sandbox_and_owner() {
    let exact = MintObservation::Read(CanonicalMint { sandbox: "sbx_owned", owner: "owner", operation: "mint_exact" });
    let other_owner = MintObservation::Read(CanonicalMint { sandbox: "sbx_owned", owner: "other", operation: "mint_other" });
    let other_sandbox = MintObservation::Read(CanonicalMint { sandbox: "sbx_other", owner: "owner", operation: "mint_other" });
    let present = retained_mint("sbx_owned", "owner", false, exact);
    let foreign = retained_mint("sbx_owned", "owner", true, other_owner);
    let wrong_sandbox = retained_mint("sbx_owned", "owner", true, other_sandbox);
    let missing = retained_mint("sbx_owned", "owner", true, MintObservation::Absent);
    let absent = retained_mint("sbx_owned", "owner", false, MintObservation::Absent);
    let invalid = retained_mint("sbx_owned", "owner", false, MintObservation::Unreadable);
    assert((present matches MintRetention::Operation(value) && value@ == "mint_exact"@) && foreign is MissingProof && wrong_sandbox is MissingProof && missing is MissingProof && absent is None && invalid is MissingProof); // checks retained_mint_rule with retained_mint_needs_the_exact_sandbox_and_owner in store::account_erasure::executor::providers::tests::issuance_custody_distinguishes_absent_damaged_and_foreign_evidence
}

}
