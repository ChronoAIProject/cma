use cma_core_store::agent_commands::queued_interrupt::rules::{
    promoted_source, promotion_place_is_free, stored_promotion, PromotedSource, StoredPromotion,
};
use vstd::prelude::*;

verus! {
    pub fn a_repeat_promotes_the_stored_message_only(same_source: bool) {
        let plain = stored_promotion(false, false, None);
        let unread = stored_promotion(true, true, None);
        let same = stored_promotion(true, true, Some(same_source));
        let added = stored_promotion(true, false, None);
        let dropped = stored_promotion(false, true, None);
        assert(plain == StoredPromotion::Without && unread == StoredPromotion::Compare && (same == StoredPromotion::Keep) == same_source && (same == StoredPromotion::Conflict) == !same_source && added == StoredPromotion::Conflict && dropped == StoredPromotion::Conflict); // checks stored_promotion_rule with queued_interrupt_client::a_repeat_promotes_the_stored_message_only in queued_interrupt::a_repeat_promotes_the_stored_message_only
    }

    pub fn only_a_new_promotion_withdraws_its_message() {
        let stored = promoted_source(true, true);
        let fresh = promoted_source(true, false);
        let damaged = promoted_source(false, true);
        let absent = promoted_source(false, false);
        assert(stored == PromotedSource::Return && fresh == PromotedSource::Withdraw && damaged == PromotedSource::Corrupt && absent == PromotedSource::NotFound); // checks promoted_source_rule with queued_interrupt_client::only_a_new_promotion_withdraws_its_message in queued_interrupt::only_a_new_promotion_withdraws_its_message
    }

    pub fn one_message_waits_behind_the_turn(waiting: bool) {
        let free = promotion_place_is_free(waiting);
        assert(free == !waiting); // checks promotion_place_rule with queued_interrupt_client::one_message_waits_behind_the_turn in queued_interrupt::one_message_waits_behind_the_turn
    }
}
