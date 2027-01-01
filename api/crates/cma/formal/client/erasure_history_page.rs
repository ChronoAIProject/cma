use cma::store::account_erasure::ownership_rules::{
    candidate_lineage_ids_prefix, history_attribution_holds, history_attribution_len,
    history_attribution_matches, history_page_roots, history_page_roots_prefix, match_history_row,
    HistoryAttribution, HistoryPageRow,
};
use vstd::prelude::*;

verus! {

fn historical_page_keeps_query_and_attributed_roots_from_both_ends() {
    let included: &[bool] = &[true];
    let attributed = HistoryAttribution::CachedParents(included);
    let unattributed = HistoryAttribution::CachedParents(&[]);
    proof! {
        assert(included@ =~= seq![true]);
        assert(history_attribution_holds(attributed)) by {
            assert(history_attribution_len(attributed) == 1);
            assert(history_attribution_matches(attributed, 0));
        }
        assert(!history_attribution_holds(unattributed));
    }
    let include = match_history_row(attributed);
    let exclude = match_history_row(unattributed);
    let rows = vec![
        HistoryPageRow { roots: vec!["other", "shared"], attributions: vec![exclude, include] },
        HistoryPageRow { roots: vec!["organization", "shared"], attributions: vec![include, exclude] },
    ];
    proof! {
        reveal_with_fuel(history_page_roots_prefix, 3);
        reveal_with_fuel(candidate_lineage_ids_prefix, 3);
        let query = history_page_roots_prefix(rows@, 2, None);
        let member = history_page_roots_prefix(rows@, 2, Some(0));
        let other = history_page_roots_prefix(rows@, 2, Some(1));
        assert(query.contains("organization"@) && query.contains("other"@) && query.contains("shared"@));
        assert(member.contains("organization"@) && member.contains("shared"@) && !member.contains("other"@));
        assert(other.contains("other"@) && other.contains("shared"@) && !other.contains("organization"@));
    }
    let result = history_page_roots(&rows, 2);
    let ghost query = result.query.deep_view();
    let ghost member = result.interested@[0].deep_view();
    let ghost other = result.interested@[1].deep_view();
    assert(query.contains("organization"@) && query.contains("other"@) && query.contains("shared"@) && member.contains("organization"@) && member.contains("shared"@) && !member.contains("other"@) && other.contains("other"@) && other.contains("shared"@) && !other.contains("organization"@)); // checks erasure_history_page_roots_rule with historical_page_keeps_query_and_attributed_roots_from_both_ends in store::account_erasure::context::history::historical_protection_uses_both_page_ends_and_keeps_a_shared_root
}

}
