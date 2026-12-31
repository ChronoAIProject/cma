use cma_core_store::sealed_retirement_discovery::rules::*;
use vstd::prelude::*;

verus! {
    pub fn invalid_page_wins_over_empty_buckets() {
        let expired = retirement_page_mode(200, 200, false, true);
        let empty = retirement_page_mode(200, 200, true, true);
        let accepted = retirement_page_mode(200, 200, true, false);
        let too_large = retirement_page_mode(201, 200, true, false);
        assert(expired is Invalid && empty is Empty && accepted is Scan && too_large is Invalid); // checks retirement_page_mode_rule as sealed-retirement-page-mode with sealed_retirement_discovery_client::invalid_page_wins_over_empty_buckets in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }

    pub fn cursor_keeps_exact_last_scanned_id() {
        let start = retirement_page_key(None);
        let after = retirement_page_key(Some("sbx_previous"));
        assert(start is StringId && (after matches RetirementPageKey::After(key) && key@ == "sbx_previous"@)); // checks retirement_page_key_rule as sealed-retirement-page-key with sealed_retirement_discovery_client::cursor_keeps_exact_last_scanned_id in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }

    pub fn continuation_belongs_to_the_last_scanned_row() {
        let early = retirement_page_checkpoint(49, 50);
        let last = retirement_page_checkpoint(50, 50);
        let extra = retirement_page_checkpoint(51, 50);
        assert(!early && last && !extra); // checks retirement_page_checkpoint_rule as sealed-retirement-page-checkpoint with sealed_retirement_discovery_client::continuation_belongs_to_the_last_scanned_row in sealed_retirement_discovery::retirement_scan_uses_the_original_scope_and_boundary
    }
}
