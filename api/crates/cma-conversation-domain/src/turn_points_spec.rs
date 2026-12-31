verus! {

pub open spec fn turn_point_rule(turn: u64, named: Option<u64>, same_facts: bool, matched: bool) -> bool {
    matched <==> named == Some(turn) && same_facts
}

pub open spec fn reported_usage(turn: u64, row: UsagePoint) -> Option<(u64, u64)> {
    match row {
        UsagePoint::Final { input, output } => Some((input, output)),
        UsagePoint::Update { turn: named, input, output } => if named == Some(turn) { Some((input, output)) } else { None },
        UsagePoint::Other => None,
    }
}

pub open spec fn usage_point_rule(turn: u64, row: UsagePoint, certified: Option<(u64, u64)>, matched: bool) -> bool {
    matched <==> reported_usage(turn, row) == certified
}

pub open spec fn turn_end_point_rule(turn: u64, row: TurnEndPoint, source_completed: bool, same_time: bool, matched: bool) -> bool {
    matched <==> same_time && match row {
        TurnEndPoint::Completed { turn: named } => source_completed && named == turn,
        TurnEndPoint::Failed { turn: named, certified } => !source_completed && certified && named == turn,
        TurnEndPoint::Interrupted { turn: named, certified } => !source_completed && certified && named == turn,
        TurnEndPoint::Other => false,
    }
}

pub open spec fn prewrite_point_rule(turn: u64, operation: Option<u64>, same_time: bool, matched: bool) -> bool {
    matched <==> same_time && operation is Some && operation->Some_0 + 1 == turn
}

}
