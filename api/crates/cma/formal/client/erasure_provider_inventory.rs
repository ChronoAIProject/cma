use cma::store::account_erasure::provider_inventory_rules::*;
use vstd::prelude::*;

verus! {

fn missing_custody_prevents_the_provider_read() {
    let incomplete = provider_read_allowed(true);
    let complete = provider_read_allowed(false);
    assert(!incomplete && complete); // checks provider_read_allowed_rule with missing_custody_prevents_the_provider_read in store::account_erasure::executor::tests::a_mint_without_a_returned_key_id_is_never_proved_absent_by_known_ids
}

fn both_retained_identities_select_the_original_provider_key() {
    let rows: &[ProviderKeyMatch<'_>] = &[
        ProviderKeyMatch { key: "unrelated", retained_operation: false, retained_key: false },
        ProviderKeyMatch { key: "from-mint", retained_operation: true, retained_key: false },
        ProviderKeyMatch { key: "known-key", retained_operation: false, retained_key: true },
        ProviderKeyMatch { key: "last-mint", retained_operation: true, retained_key: false },
    ];
    let keys = matching_provider_keys(rows);
    proof! {
        reveal_with_fuel(provider_key_prefix, 5);
        assert(provider_key_prefix(rows@, rows@.len()) =~= seq!["from-mint", "known-key", "last-mint"]);
    }
    assert(keys@ =~= seq!["from-mint", "known-key", "last-mint"]); // checks provider_matching_keys_rule with both_retained_identities_select_the_original_provider_key in store::account_erasure::executor::providers::tests::issued_inventory_matches_the_full_list_by_original_key_or_mint
}

}
