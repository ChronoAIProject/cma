verus! {

pub open spec fn suggestion_range_rule(after: u64, through: u64, limit: u64, readable: bool) -> bool {
    readable <==> through as int - after as int <= limit as int
}

pub open spec fn suggestion_lineage_rule(agent: Option<u64>, parent: Option<u64>, runs: bool) -> bool {
    runs <==> agent.is_some() && agent != Some(0u64) && parent.is_some() && parent != Some(0u64)
}

pub open spec fn suggestion_turn_rule(
    allowed: bool, completed: Option<(u64, u64)>, limit: u64, turn: Option<SuggestionTurn>,
) -> bool {
    match completed {
        None => turn.is_none(),
        Some((started, ended)) => {
            let events = if ended >= started { ended as int - started as int } else { 0int };
            &&& turn.is_some() <==> allowed && started > 0 && events < limit as int
            &&& turn.is_some() ==> turn.unwrap().after as int + 1 == started as int
            &&& turn.is_some() ==> turn.unwrap().through == ended
        },
    }
}

pub open spec fn suggestion_batch_step_rule(
    previous: Option<u64>, sequence: u64, same_agent: bool, accepted: bool,
) -> bool {
    accepted <==> same_agent && (previous.is_some() ==> sequence as int == previous.unwrap() as int + 1)
}

pub open spec fn suggestion_batch_end_rule(last: Option<u64>, head: u64, complete: bool) -> bool {
    complete <==> last == Some(head)
}

pub open spec fn suggestion_row_rule(
    sequence: u64, turn: SuggestionTurn, stored: bool, accepted: bool,
) -> bool {
    accepted <==> (turn.after < sequence && sequence <= turn.through ==> stored)
}

pub open spec fn suggestion_read_error_rule<E, D>(observed: Result<E, D>, unavailable: E, reported: E) -> bool {
    match observed {
        Ok(error) => reported == error,
        Err(_) => reported == unavailable,
    }
}

}
