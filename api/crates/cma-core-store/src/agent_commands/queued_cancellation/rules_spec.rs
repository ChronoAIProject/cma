verus! {
    pub open spec fn same_intent_rule(retained: &str, requested: &str, same: bool) -> bool {
        same <==> retained@ == requested@
    }

    pub open spec fn withdrawal_observation_rule(
        current: bool, retained: bool, in_turn: bool, observed: u64, stored: u64, result: Observation,
    ) -> bool {
        result == if current {
            Observation::Current
        } else if retained && in_turn && observed + 1 == stored {
            Observation::ComparePrior(observed)
        } else {
            Observation::Stale
        }
    }

    pub open spec fn prior_observation_rule(same_agent: bool, observation: bool, holds: bool) -> bool {
        holds <==> (same_agent && observation)
    }

    pub open spec fn source_superseded_rule(expected: u64, stored: u64, superseded: bool) -> bool {
        superseded <==> expected < stored
    }

    pub open spec fn lane_covers_source_rule(last_order: u64, source: u64, covers: bool) -> bool {
        covers <==> source <= last_order
    }

    pub open spec fn receipt_order_rule(last_order: u64, order: Option<u64>) -> bool {
        match order {
            Some(next) => next == last_order + 1 && next <= i64::MAX,
            None => last_order >= i64::MAX,
        }
    }

    pub open spec fn receipt_place_rule(order: u64, revision: u64, place: Option<ReceiptPlace>) -> bool {
        match place {
            Some(found) => revision > 0 && found.after_order == order && found.source_revision == revision - 1,
            None => order > i64::MAX || revision == 0 || revision - 1 > i64::MAX,
        }
    }

    pub open spec fn edit_attempt_rule(end: AttemptEnd, next: NextAttempt) -> bool {
        next == match end {
            AttemptEnd::Driver { transient, duplicate } if transient || duplicate => NextAttempt::AfterYield,
            AttemptEnd::CommitAborted => NextAttempt::AtOnce,
            _ => NextAttempt::Unavailable,
        }
    }
}
