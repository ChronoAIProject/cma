verus! {
    pub open spec fn stored_promotion_rule(requested: bool, stored: bool, same_source: Option<bool>, result: StoredPromotion) -> bool {
        result == if !requested && !stored {
            StoredPromotion::Without
        } else if !requested || !stored || same_source == Some(false) {
            StoredPromotion::Conflict
        } else if same_source is None {
            StoredPromotion::Compare
        } else {
            StoredPromotion::Keep
        }
    }

    pub open spec fn promoted_source_rule(found: bool, existing: bool, result: PromotedSource) -> bool {
        result == if found {
            if existing { PromotedSource::Return } else { PromotedSource::Withdraw }
        } else {
            if existing { PromotedSource::Corrupt } else { PromotedSource::NotFound }
        }
    }

    pub open spec fn promotion_place_rule(waiting: bool, free: bool) -> bool {
        free <==> !waiting
    }
}
