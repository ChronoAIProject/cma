use cma_core_store::work_claim_authority::rules::*;
use vstd::prelude::*;

verus! {
    pub fn ordinary_work_requires_a_missing_maintenance_field() {
        let guard = ordinary_ledger_guard();
        proof { reveal_strlit("ledger_maintenance"); reveal_strlit("$exists"); }
        assert(guard.field@ == "ledger_maintenance"@ && guard.operator@ == "$exists"@ && !guard.exists); // checks ordinary_ledger_guard_rule with work_claim_authority_client::ordinary_work_requires_a_missing_maintenance_field in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn live_work_fence_must_fit_signed_bson_and_have_a_holder() {
        let last = held_work_fence("member", 9_223_372_036_854_775_807u64);
        let over = held_work_fence("member", 9_223_372_036_854_775_808u64);
        let zero = held_work_fence("member", 0);
        let empty = held_work_fence("", 1);
        proof { reveal_strlit("member"); reveal_strlit(""); }
        assert("member"@.len() == 6);
        assert(""@.len() == 0);
        assert(last == Some(9_223_372_036_854_775_807i64) && over is None && zero is None && empty is None); // checks held_work_fence_rule as work-claim-authority-held with work_claim_authority_client::live_work_fence_must_fit_signed_bson_and_have_a_holder in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn deadline_clause_is_absent_or_uses_the_exact_value() {
        let absent = acquisition_deadline(None);
        let present = acquisition_deadline(Some(20_000));
        assert(absent is Due && (present matches AcquisitionDeadline::Future(value) && value == 20_000)); // checks acquisition_deadline_rule as work-claim-authority-deadline with work_claim_authority_client::deadline_clause_is_absent_or_uses_the_exact_value in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn no_stored_time_is_both_due_and_held() {
        let due = server_time_test(StoredTime::Due);
        let held = server_time_test(StoredTime::Held);
        assert(server_time_passes(due, Some(7int), 7) && !server_time_passes(held, Some(7int), 7) && server_time_passes(held, Some(8int), 7) && !server_time_passes(due, Some(8int), 7) && !server_time_passes(due, None, 7) && !server_time_passes(held, None, 7)); // checks server_time_rule as work-claim-authority-clock with work_claim_authority_client::no_stored_time_is_both_due_and_held in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn a_live_or_unreadable_lease_keeps_its_work() {
        let plan = availability_plan();
        proof { reveal_strlit("missing"); reveal_strlit("null"); reveal_strlit("string"); }
        let ghost free = StoredWork { ready: Some(5int), lease_type: "null"@, lease: None };
        let ghost ended = StoredWork { ready: Some(5int), lease_type: "string"@, lease: Some(7int) };
        let ghost live = StoredWork { ready: Some(5int), lease_type: "string"@, lease: Some(8int) };
        let ghost broken = StoredWork { ready: Some(5int), lease_type: "string"@, lease: None };
        let ghost early = StoredWork { ready: Some(8int), lease_type: "missing"@, lease: None };
        assert("string"@.len() == 6 && "null"@.len() == 4 && "missing"@.len() == 7);
        assert(work_available(plan, free, 7) && work_available(plan, ended, 7) && !work_available(plan, live, 7) && !work_available(plan, broken, 7) && !work_available(plan, early, 7)); // checks availability_rule as work-claim-authority-available with work_claim_authority_client::a_live_or_unreadable_lease_keeps_its_work in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn both_copies_of_a_held_expiry_agree(row: Ghost<StoredExpiry>, convert: Ghost<spec_fn(Option<Seq<char>>) -> Option<int>>, now: Ghost<int>) {
        let plan = held_expiry_plan();
        assert(expiry_held(plan, row@, convert@, now@) <==> row@.column == row@.aggregate && convert@(row@.column) is Some && convert@(row@.column)->Some_0 > now@); // checks held_expiry_rule as work-claim-authority-expiry with work_claim_authority_client::both_copies_of_a_held_expiry_agree in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }
}
