verus! {

pub open spec fn log_origin_rule(creation: Option<bool>, origin: LogOrigin) -> bool {
    &&& origin is Accept <==> creation == Some(true)
    &&& origin is Missing <==> creation is None
}

pub open spec fn turn_start_rule(opened: bool, named: u64, sequence: u64, open: bool, model: bool, start: TurnStart) -> bool {
    let placed = opened && named == sequence;
    match start {
        TurnStart::Accept => placed && !open && model,
        TurnStart::NoConversation => !opened,
        TurnStart::Misplaced => opened && named != sequence,
        TurnStart::Nested => placed && open,
        TurnStart::InvalidModel => placed && !open && !model,
    }
}

pub open spec fn queued_row_rule(consumed: Option<bool>, same_content: Option<bool>, agrees: bool) -> bool {
    let held = consumed is Some && same_content == Some(true);
    let gone = same_content is None && consumed != Some(false);
    agrees <==> held || gone
}

}
