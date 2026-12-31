use cma_core_store::sandbox_storage::runtime_loss::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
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

    pub fn only_a_revive_is_in_flight(lease: u8) {
        let revive = revive_in_flight(Some((MajorOpKind::ReviveSandbox, lease)));
        let pause = revive_in_flight(Some((MajorOpKind::PauseSandbox, lease)));
        let idle = revive_in_flight(None::<(MajorOpKind, u8)>);
        assert(revive == Some(lease) && pause is None && idle is None); // checks revive_in_flight_rule with runtime_loss_client::only_a_revive_is_in_flight in runtime_loss::only_a_revive_is_in_flight
    }

    pub fn a_lease_is_written_only_when_it_changed() {
        let kept = lease_column(Some(&4u8), Some(&4u8), |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let changed = lease_column(Some(&4u8), Some(&5u8), |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let ended = lease_column(Some(&4u8), None, |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let begun = lease_column(None, Some(&5u8), |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b });
        let ghost written = changed == LeaseColumn::Set(Some(&5u8)) && ended == LeaseColumn::Set(None::<&u8>) && begun == LeaseColumn::Set(Some(&5u8));
        assert(kept is Omitted && written); // checks lease_column_rule with runtime_loss_client::a_lease_is_written_only_when_it_changed in runtime_loss::the_operation_lease_is_written_only_when_it_changed
    }

    proof fn a_field_lost_refuses(row: ReviveRow, i: int)
        requires 0 <= i < row.fields@.len() && !admitted_field_stored(row.fields@[i]),
        ensures !revive_row_confirmed(row),
    {
    }

    proof fn a_field_left_refuses(row: ReviveRow, i: int)
        requires 0 <= i < row.reset_present@.len() && !reset_field_gone(row.reset_present@, i),
        ensures !revive_row_confirmed(row),
    {
    }

    pub fn a_revive_needs_its_stored_row(fields: &[AdmittedField<'_>], absent: &[AdmittedField<'_>], other: &[AdmittedField<'_>], gone: &[bool], left: &[bool])
        requires
            fields@ == seq![AdmittedField { name: "record", stored: Some(false) }, AdmittedField { name: "op_attempt", stored: Some(true) }],
            absent@ == seq![AdmittedField { name: "op_attempt", stored: None }],
            other@ == seq![AdmittedField { name: "op_attempt", stored: Some(false) }],
            gone@ == seq![false, false],
            left@ == seq![false, true],
    {
        proof { reveal_strlit("record"); reveal_strlit("op_attempt"); }
        let plain = revive_confirmed(false, None);
        let missing = revive_confirmed(true, None);
        let exact = revive_confirmed(true, Some(ReviveRow { fields, reset_present: gone }));
        let old = revive_confirmed(true, Some(ReviveRow { fields, reset_present: left }));
        let unset = revive_confirmed(true, Some(ReviveRow { fields: absent, reset_present: gone }));
        let changed = revive_confirmed(true, Some(ReviveRow { fields: other, reset_present: gone }));
        proof {
            assert("op_attempt"@.len() != "record"@.len());
            assert(revive_row_confirmed(ReviveRow { fields, reset_present: gone }));
            a_field_left_refuses(ReviveRow { fields, reset_present: left }, 1);
            a_field_lost_refuses(ReviveRow { fields: absent, reset_present: gone }, 0);
            a_field_lost_refuses(ReviveRow { fields: other, reset_present: gone }, 0);
        }
        assert(plain && !missing && exact && !old && !unset && !changed); // checks revive_confirmed_rule with runtime_loss_client::a_revive_needs_its_stored_row in runtime_loss::a_revive_needs_its_stored_row
    }
}
