use cma_core_store::sandbox_storage::exclusive_sessions::rules::*;
use vstd::prelude::*;

verus! {
    pub fn linked_exclusive_epoch_bson(epoch: u64) {
        let stored = exclusive_epoch_bson(epoch);
        let last_positive = exclusive_epoch_bson(9_223_372_036_854_775_807);
        let first_negative = exclusive_epoch_bson(9_223_372_036_854_775_808);
        let maximum = exclusive_epoch_bson(u64::MAX);
        let ghost exact = (epoch <= i64::MAX as u64 ==> stored as int == epoch as int)
            && last_positive == i64::MAX && first_negative == i64::MIN && maximum == -1;
        assert(exact); // checks exclusive_epoch_bson_rule with exclusive_sessions_client::linked_exclusive_epoch_bson in exclusive_sessions::exclusive_authority_uses_the_legacy_signed_epoch
    }

    pub fn linked_exclusive_stamp_millis(millis: i64) {
        let stamp = exclusive_stamp_millis(millis);
        let retained = exclusive_stamp_millis(15_009);
        let clamped = exclusive_stamp_millis(-9);
        assert((millis > 0 ==> stamp as int == millis as int) && retained == 15_009 && clamped == 0); // checks exclusive_stamp_millis_rule with exclusive_sessions_client::linked_exclusive_stamp_millis in exclusive_sessions::desktop_time_projection_keeps_the_original_epoch_floor
    }
}
