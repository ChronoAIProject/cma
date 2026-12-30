verus! {
    pub open spec fn legacy_bounded_rule(
        message: bool, first: bool, dispatch: u64, turn: u64, head: u64, result: bool,
    ) -> bool {
        result <==> message && !first && dispatch < turn && turn as int - dispatch as int == 1 && dispatch <= head
    }

    pub open spec fn legacy_sequence_rule(expected: Option<u64>, observed: u64, result: bool) -> bool {
        !result <==> (expected.is_none() || expected.unwrap() != observed)
    }

    pub open spec fn legacy_point_rule(prior: Option<u64>, sequence: u64, wrong_dispatch: bool, wrong_turn: bool, unusable: bool, result: PointAction) -> bool {
        let contradiction = if prior.is_some() { prior } else if wrong_dispatch || wrong_turn { Some(sequence) } else { None };
        match result {
            PointAction::Contradiction(at) => contradiction == Some(at),
            PointAction::Feed => contradiction.is_none() && !unusable,
            PointAction::Skip => contradiction.is_none() && unusable,
        }
    }

    pub open spec fn legacy_result_rule(contradiction: Option<u64>, unusable: bool, result: EvidenceResult) -> bool {
        match result {
            EvidenceResult::Contradiction(at) => contradiction == Some(at),
            EvidenceResult::Unavailable => contradiction.is_none() && unusable,
            EvidenceResult::Complete => contradiction.is_none() && !unusable,
        }
    }
}
