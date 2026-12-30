verus! {
    pub open spec fn legacy_bounded_rule(
        message: bool, first: bool, dispatch: u64, turn: u64, head: u64, result: bool,
    ) -> bool {
        result <==> message && !first && dispatch < turn && turn as int - dispatch as int == 1 && dispatch <= head
    }

    pub open spec fn legacy_sequence_rule(expected: Option<u64>, observed: u64, result: bool) -> bool {
        !result <==> (expected.is_none() || expected.unwrap() != observed)
    }

    pub open spec fn legacy_point_rule(sequence: u64, wrong_dispatch: bool, wrong_turn: bool, unusable: bool, result: PointAction) -> bool {
        let valid = !wrong_dispatch && !wrong_turn;
        match result {
            PointAction::Contradiction(at) => !valid && at == sequence,
            PointAction::Feed => valid && !unusable,
            PointAction::Skip => valid && unusable,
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
