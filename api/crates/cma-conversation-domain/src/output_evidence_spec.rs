verus! {

pub open spec fn output_capture_rule(
    same_agent: bool, reader: OutputHead, agent: OutputHead,
    facts_turn: Option<u64>, index_turn: Option<u64>, requested: Option<u64>, matched: bool,
) -> bool {
    matched <==> same_agent && reader == agent && facts_turn == requested && index_turn == requested
}

pub open spec fn certified_turn_rule(
    same_agent: bool, index_through: u64, through: u64, reader: TurnReferences, facts: TurnReferences, matched: bool,
) -> bool {
    matched <==> same_agent && reader == facts && index_through <= through
}

pub open spec fn output_source_rule(turn: u64, through: u64, source: u64, inside: bool) -> bool {
    inside <==> turn < source <= through
}

pub open spec fn output_counters_rule(after: AgentOutputTotals, before: AgentOutputTotals, consecutive: bool) -> bool {
    consecutive <==> after == before
}

pub open spec fn indexed_tool_change_result(
    tool: &AgentToolOutputState, source: u64, item: u64,
    before: &AgentOutputTotals, after: &AgentOutputTotals, result: Result<(), IndexedToolChangeError>,
) -> bool {
    let starts = tool.start_sequence == source;
    let finishes = tool.terminal_sequence == Some(source);
    let start_count = if starts { 1int } else { 0int };
    let finish_count = if finishes { 1int } else { 0int };
    let within_change = item == tool.item_ordinal && tool.start_sequence <= source
        && (tool.output_sequence matches Some(point) ==> point <= source)
        && (tool.terminal_sequence matches Some(point) ==> point <= source);
    let counters_match = after.items as int - before.items as int == start_count
        && after.tool_starts as int - before.tool_starts as int == start_count
        && after.tool_finishes as int - before.tool_finishes as int == finish_count
        && after.messages == before.messages && after.nonempty_messages == before.nonempty_messages
        && after.text == before.text;
    if !within_change {
        result == Err::<(), _>(IndexedToolChangeError::References)
    } else if starts && (item != before.items || before.text.open_bytes > 0) {
        result == Err::<(), _>(IndexedToolChangeError::Item)
    } else if !starts && !finishes {
        result == Err::<(), _>(IndexedToolChangeError::Unrelated)
    } else if !counters_match {
        result == Err::<(), _>(IndexedToolChangeError::Counters)
    } else {
        result == Ok::<(), IndexedToolChangeError>(())
    }
}

pub open spec fn tool_point_call(event: AgentOutputEvent) -> Option<Seq<char>> {
    match event {
        AgentOutputEvent::ToolStarted { call_id, .. } => Some(call_id@),
        AgentOutputEvent::ToolUpdated { call_id, .. } => Some(call_id@),
        AgentOutputEvent::ToolOutput { call_id } => Some(call_id@),
        _ => None,
    }
}

pub open spec fn tool_point_finished(event: AgentOutputEvent) -> bool {
    match event {
        AgentOutputEvent::ToolStarted { status, .. } => status@ == "completed"@ || status@ == "failed"@,
        AgentOutputEvent::ToolUpdated { status, .. } => status@ == "completed"@ || status@ == "failed"@,
        _ => false,
    }
}

pub open spec fn tool_point_rule(
    first: bool, terminal_row: bool, call_id: &str, event: AgentOutputEvent, result: Result<(), ToolPointRefusal>,
) -> bool {
    let named = tool_point_call(event);
    let same_call = named == Some(call_id@);
    let opens = first ==> event is ToolStarted && same_call;
    match result {
        Err(ToolPointRefusal::Start) => !opens,
        Err(ToolPointRefusal::Kind) => opens && named is None,
        Err(ToolPointRefusal::Call) => opens && named is Some && !same_call,
        Err(ToolPointRefusal::Terminal) => opens && same_call && terminal_row && !tool_point_finished(event),
        Ok(()) => opens && same_call && (terminal_row ==> tool_point_finished(event)),
    }
}

pub open spec fn open_message_rule(active_turn: Option<u64>, turn: u64, text: AgentTextOutputTotals, open: bool) -> bool {
    open <==> active_turn == Some(turn) && text.open_bytes > 0
}

pub open spec fn open_message_extent_rule(text: AgentTextOutputTotals, held: usize, matched: bool) -> bool {
    matched <==> held == text.open_bytes
}

}
