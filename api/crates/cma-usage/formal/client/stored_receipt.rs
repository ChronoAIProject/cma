use cma_usage::{budget::BudgetPolicy, certified_units, StoredParent, StoredReceipt};
use cma_usage::completeness_contract::{digest_valid, text_valid};
use vstd::prelude::*;

verus! {

pub fn check_certified_units(producer: &str, id: &str, digest: &str, policy: &BudgetPolicy)
    requires
        text_valid(producer@),
        text_valid(id@),
        digest_valid(digest@),
        policy.input_token_units == 2,
        policy.output_token_units == 3,
{
    proof {
        reveal_strlit("owner");
        reveal_strlit("other-owner");
        assert("owner"@ != "other-owner"@);
    }
    let parent = StoredParent {
        owner: "owner", agent: "agent", turn_sequence: Some(2), runtime_generation: Some(3), policy,
    };
    let receipt = StoredReceipt {
        producer, id, digest, owner: "owner", agent: "agent", turn_sequence: 2,
        runtime_generation: 3, input_tokens: 7, output_tokens: 4,
    };
    let accepted = certified_units(receipt, parent);
    assert(accepted == Some(26u64)); // checks certified_units_rule as stored_receipt_units with check_certified_units in store::budget::certification::tests::stored_certification_checks_receipt_scope_and_signed_value
    let wrong_owner = StoredReceipt { owner: "other-owner", ..receipt };
    let rejected_owner = certified_units(wrong_owner, parent);
    assert(rejected_owner.is_none());
    let no_turn = StoredParent { turn_sequence: None, ..parent };
    let rejected_turn = certified_units(receipt, no_turn);
    assert(rejected_turn.is_none());
    let no_generation = StoredParent { runtime_generation: Some(0), ..parent };
    let zero_receipt = StoredReceipt { runtime_generation: 0, ..receipt };
    let rejected_generation = certified_units(zero_receipt, no_generation);
    assert(rejected_generation.is_none());
    let too_much = StoredReceipt { input_tokens: i64::MAX as u64, ..receipt };
    let rejected_value = certified_units(too_much, parent);
    assert(rejected_value.is_none());
}

}
