use cma_core_store::sandbox_storage::runtime_loss::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_missed_write_reads_the_fence_once() {
        let stored = loss_replacement(1, None);
        let missed = loss_replacement(0, None);
        let stale = loss_replacement(0, Some(true));
        let moved = loss_replacement(0, Some(false));
        assert(stored is Stored && missed is ReadFence && stale is Stale && moved is Superseded); // checks loss_replacement_rule with runtime_loss_client::a_missed_write_reads_the_fence_once in runtime_loss::a_missed_write_reads_the_fence_once
    }

    pub fn only_a_kept_runtime_is_retained() {
        let kept = ReviveFacts { in_flight: true, retains_runtime: true, suspended: true, native_claim: true };
        let retained = loss_revive(kept);
        let without_claim = loss_revive(ReviveFacts { in_flight: true, retains_runtime: true, suspended: true, native_claim: false });
        let replaced = loss_revive(ReviveFacts { in_flight: true, retains_runtime: false, suspended: true, native_claim: true });
        let idle = loss_revive(ReviveFacts { in_flight: false, retains_runtime: true, suspended: true, native_claim: true });
        assert(retained is Retained && without_claim is Direct && replaced is Direct && idle is None); // checks loss_revive_rule with runtime_loss_client::only_a_kept_runtime_is_retained in runtime_loss::only_a_kept_native_claim_makes_a_retained_revive
    }

    pub fn an_image_needs_its_revive() {
        let unowned = loss_marks(false, true, false);
        let revived = loss_marks(true, true, false);
        let retired = loss_marks(false, false, true);
        let ghost kept = revived is Some && revived->0.revives && !revived->0.clears_image && !revived->0.retires;
        let ghost cleared = retired is Some && !retired->0.revives && retired->0.clears_image && retired->0.retires;
        assert(unowned is None && kept && cleared); // checks loss_marks_rule with runtime_loss_client::an_image_needs_its_revive in runtime_loss::an_image_needs_its_revive
    }

    pub fn a_direct_revive_names_only_a_kept_claim() {
        let first = direct_revive(0, Some((false, true)));
        let later = direct_revive(4, Some((true, true)));
        let bare = direct_revive(4, Some((false, false)));
        let ghost epochs = first.epoch is None && later.epoch == Some(4i64);
        assert(epochs && first.names_claim && !later.names_claim && !bare.names_claim); // checks direct_revive_rule with runtime_loss_client::a_direct_revive_names_only_a_kept_claim in runtime_loss::a_direct_revive_names_only_a_kept_claim
    }

    pub fn a_revive_needs_its_stored_row() {
        let plain = revive_confirmed(false, None);
        let missing = revive_confirmed(true, None);
        let old = revive_confirmed(true, Some(ReviveRow { fields_equal: true, reset_absent: false }));
        let exact = revive_confirmed(true, Some(ReviveRow { fields_equal: true, reset_absent: true }));
        assert(plain && !missing && !old && exact); // checks revive_confirmed_rule with runtime_loss_client::a_revive_needs_its_stored_row in runtime_loss::a_revive_needs_its_stored_row
    }
}
