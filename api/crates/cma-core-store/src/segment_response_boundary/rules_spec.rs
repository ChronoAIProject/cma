verus! {
    pub open spec fn response_scan_rule(turn: u64, through: u64, result: BoundaryScan) -> bool {
        let maximum = i64::MAX as int;
        match result {
            BoundaryScan::Exhausted => turn == through,
            BoundaryScan::TurnOutsideBson => turn != through && turn as int > maximum,
            BoundaryScan::BoundaryOutsideBson =>
                turn != through && turn as int <= maximum && through as int > maximum,
            BoundaryScan::Read { turn: lower, through: upper } =>
                turn != through && lower as int == turn as int && upper as int == through as int,
        }
    }

    pub open spec fn response_coordinate_rule(
        turn: u64, through: u64, observed: Option<i64>, result: Option<u64>,
    ) -> bool {
        let inside = observed.is_some() && (turn as int) < observed.unwrap() as int
            && observed.unwrap() as int <= through as int;
        match result {
            None => !inside,
            Some(value) => inside && value as int == observed.unwrap() as int,
        }
    }
}
