use cma_types::{clock::utc_text_result, content_digest::order::lex_less};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn exclusive_epoch_bson_rule(epoch: u64, stored: i64) -> bool {
        (stored as int) == if (epoch as int) <= i64::MAX { epoch as int }
            else { epoch as int - (u64::MAX as int + 1) }
    }

    pub open spec fn exclusive_stamp_millis_rule(millis: i64, clamped: u64) -> bool {
        &&& (clamped == 0) == (millis <= 0)
        &&& millis > 0 ==> (clamped as int) == (millis as int)
    }

    pub open spec fn exclusive_parent_fence_rule(previous: Option<u64>, fence: ParentFence) -> bool {
        match previous {
            None => fence == ParentFence::Advance,
            Some(epoch) => fence matches ParentFence::Keep(stored)
                && exclusive_epoch_bson_rule(epoch, stored),
        }
    }

    pub open spec fn exclusive_observed_epoch_rule(stored: Option<i64>, epoch: Option<u64>) -> bool {
        &&& (epoch is Some) == (stored matches Some(value) && value >= 0)
        &&& epoch matches Some(value) ==> stored matches Some(original) && original as int == value as int
    }

    pub open spec fn exclusive_renewal_rule(matched: u64, confirmed: bool) -> bool {
        confirmed == (matched == 1)
    }

    pub open spec fn exclusive_admission_rule(
        session: &str, upsert: Option<Option<&str>>, matched: u64, modified: u64,
        result: ExclusiveAdmission,
    ) -> bool {
        &&& (result is Inserted) == (upsert matches Some(Some(id)) && id@ == session@)
        &&& (result is InspectRetained) == (upsert is None && matched == 1 && modified == 0)
    }

    pub open spec fn exclusive_retained_reclaim_rule(expiry: &str, now: &[u8], result: ExclusiveReclaim) -> bool {
        let invalid = utc_text_result(expiry, None);
        match result {
            ExclusiveReclaim::Unknown => invalid,
            ExclusiveReclaim::Live => !invalid && lex_less(now@, expiry.spec_bytes()),
            ExclusiveReclaim::Expired => !invalid && (
                expiry.spec_bytes() == now@ || lex_less(expiry.spec_bytes(), now@)
            ),
        }
    }
}
