verus! {

pub open spec fn exact(count: int) -> bool {
    0 <= count <= 9_007_199_254_740_991
}

pub open spec fn one_if(holds: bool) -> int {
    if holds { 1 } else { 0 }
}

pub open spec fn text_totals_empty_rule(text: AgentTextOutputTotals, empty: bool) -> bool {
    empty <==> text == (AgentTextOutputTotals { deltas: 0, finished: 0, open_bytes: 0 })
}

pub open spec fn text_open_rule(text: AgentTextOutputTotals, open: bool) -> bool {
    !open <==> text.open_bytes == 0
}

/// The items that the counters describe: finished messages, tools and the open message.
pub open spec fn counted_items(totals: AgentOutputTotals) -> int {
    totals.messages + totals.tool_starts + one_if(totals.text.open_bytes > 0)
}

pub open spec fn totals_sound(totals: AgentOutputTotals, through: u64) -> bool {
    &&& exact(through as int)
    &&& totals.items <= through && totals.text.deltas <= through
    &&& totals.items == counted_items(totals)
    &&& totals.text.finished <= totals.nonempty_messages <= totals.messages
    &&& totals.tool_finishes <= totals.tool_starts
    &&& totals.text.finished + one_if(totals.text.open_bytes > 0) <= totals.text.deltas
    &&& totals.text.open_bytes <= 0x10_0000
}

pub open spec fn output_totals_valid_rule(
    totals: AgentOutputTotals, through: u64, result: Result<(), AgentOutputRefusal>,
) -> bool {
    &&& result is Ok <==> totals_sound(totals, through)
    &&& result == Err::<(), _>(AgentOutputRefusal::CountOverflow)
        <==> exact(through as int) && totals.items <= through && counted_items(totals) > u64::MAX
    &&& result matches Err(refusal) ==> refusal is CountOverflow || refusal is Counters
}

pub open spec fn index_sound(position: AgentOutputPosition) -> bool {
    &&& totals_sound(position.totals, position.through_sequence)
    &&& 1 <= position.turn_sequence
    &&& position.totals.items <= position.changes <= position.through_sequence - position.turn_sequence
    &&& position.changes <= position.totals.items + position.totals.tool_finishes + position.totals.text.deltas
}

pub open spec fn output_index_valid_rule(
    position: AgentOutputPosition, result: Result<(), AgentOutputRefusal>,
) -> bool {
    &&& result is Ok <==> index_sound(position)
    &&& result == Err::<(), _>(AgentOutputRefusal::Interval)
        <==> totals_sound(position.totals, position.through_sequence) && !index_sound(position)
}

/// The item that text and messages extend: the open message, or else the next item.
pub open spec fn current_item(before: AgentOutputTotals) -> int {
    if before.text.open_bytes > 0 && before.items > 0 { before.items - 1 } else { before.items as int }
}

/// The change published one text suffix and finished no message.
pub open spec fn text_appended(before: AgentOutputTotals, after: AgentOutputTotals) -> bool {
    &&& after.text.deltas == before.text.deltas + 1
    &&& after.text.open_bytes > before.text.open_bytes
    &&& after.messages == before.messages && after.nonempty_messages == before.nonempty_messages
    &&& after.text.finished == before.text.finished
}

/// The change finished one message. Text that was open makes it a nonempty message.
pub open spec fn message_closed(before: AgentOutputTotals, after: AgentOutputTotals) -> bool {
    let was_open = one_if(before.text.open_bytes > 0);
    &&& after.messages == before.messages + 1
    &&& after.text.finished == before.text.finished + was_open
    &&& was_open <= after.nonempty_messages - before.nonempty_messages <= 1
    &&& after.text.deltas == before.text.deltas && after.text.open_bytes == 0
}

pub open spec fn valid_message_change_rule(change: AgentOutputChange, valid: bool) -> bool {
    let (before, after) = (change.before, change.after);
    valid <==> {
        &&& change.message_ordinal == Some(before.messages)
        &&& change.item_ordinal == current_item(before)
        &&& change.tool is None
        &&& after.tool_starts == before.tool_starts && after.tool_finishes == before.tool_finishes
        &&& after.items == before.items + one_if(before.text.open_bytes == 0)
        &&& text_appended(before, after) || message_closed(before, after)
    }
}

pub open spec fn output_index_starts_rule(sequence: u64, event: AgentOutputEvent<'_>, starts: bool) -> bool {
    starts <==> 1 <= sequence && exact(sequence as int) && event == (AgentOutputEvent::TurnStarted { turn_sequence: sequence })
}

pub open spec fn next_output_row_rule(through: u64, row: AgentOutputRow<'_>, next: bool) -> bool {
    next <==> row.same_agent && row.sequence == through + 1 && exact(row.sequence as int) && !(row.event is TurnStarted)
}

pub open spec fn stored_tool_matches_rule(
    position: AgentOutputPosition, call_id: &str, tool: AgentToolOutputState, matches: bool,
) -> bool {
    let (turn, through) = (position.turn_sequence, position.through_sequence);
    matches <==> {
        &&& tool.call_id@ == call_id@ && tool.turn_sequence == turn
        &&& tool.item_ordinal < position.totals.items
        &&& turn < tool.start_sequence <= through
        &&& tool.output_sequence matches Some(output) ==> tool.start_sequence < output <= through
        &&& tool.terminal_sequence matches Some(terminal) ==> tool.start_sequence <= terminal <= through
    }
}

pub open spec fn terminal_rule(status: &str, finished: bool) -> bool {
    finished <==> status@ == "completed"@ || status@ == "failed"@
}

pub open spec fn finished_status(status: &str) -> bool {
    status@ == "completed"@ || status@ == "failed"@
}

pub open spec fn named_call(event: AgentOutputEvent<'_>) -> Option<Seq<char>> {
    match event {
        AgentOutputEvent::ToolStarted { call_id, .. } => Some(call_id@),
        AgentOutputEvent::ToolUpdated { call_id, .. } => Some(call_id@),
        AgentOutputEvent::ToolOutput { call_id } => Some(call_id@),
        _ => None,
    }
}

/// The lookup answers exactly the tool question that the row asks.
pub open spec fn lookup_certified(
    position: AgentOutputPosition, event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>,
) -> bool {
    match tool {
        AgentOutputTool::None => named_call(event) is None,
        AgentOutputTool::Absent => named_call(event) is Some,
        AgentOutputTool::Stored(stored) => named_call(event) == Some(stored.call_id@)
            && stored.turn_sequence == position.turn_sequence
            && stored.item_ordinal < position.totals.items
            && position.turn_sequence < stored.start_sequence <= position.through_sequence
            && (stored.output_sequence matches Some(output) ==> stored.start_sequence < output <= position.through_sequence)
            && (stored.terminal_sequence matches Some(end) ==> stored.start_sequence <= end <= position.through_sequence),
    }
}

/// Text continues the open message within its bound, a final message matches its published
/// extent, and a new tool waits until the message closes.
pub open spec fn extent_fits(before: AgentOutputTotals, event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>) -> bool {
    &&& event matches AgentOutputEvent::Text { offset, bytes } ==> offset == before.text.open_bytes && 1 <= bytes <= 0x10_0000
    &&& event matches AgentOutputEvent::Message { bytes } ==> before.text.open_bytes == 0 || bytes == before.text.open_bytes
    &&& event is ToolStarted && tool is Absent ==> before.text.open_bytes == 0
}

/// The row finishes a message that carries text.
pub open spec fn speaks_text(event: AgentOutputEvent<'_>) -> bool {
    event matches AgentOutputEvent::Message { bytes } && bytes > 0
}

pub open spec fn opens_tool(event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>) -> bool {
    event is ToolStarted && tool is Absent
}

/// The row is the first one that records a finished status for its tool.
pub open spec fn finishes_tool(event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>) -> bool {
    match (event, tool) {
        (AgentOutputEvent::ToolStarted { status, .. }, AgentOutputTool::Absent) => finished_status(status),
        (AgentOutputEvent::ToolUpdated { status, .. }, AgentOutputTool::Stored(stored)) =>
            stored.terminal_sequence is None && finished_status(status),
        _ => false,
    }
}

pub open spec fn counts_change(event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>) -> bool {
    event is Text || event is Message || opens_tool(event, tool) || finishes_tool(event, tool)
}

/// Each counter moves by the facts of this one row.
pub open spec fn counted(
    before: AgentOutputTotals, event: AgentOutputEvent<'_>, tool: AgentOutputTool<'_>,
) -> AgentOutputTotals {
    let open = before.text.open_bytes > 0;
    let speaks = event is Text || event is Message;
    AgentOutputTotals {
        items: (before.items + one_if(speaks && !open || opens_tool(event, tool))) as u64,
        messages: (before.messages + one_if(event is Message)) as u64,
        nonempty_messages: (before.nonempty_messages + one_if(speaks_text(event))) as u64,
        tool_starts: (before.tool_starts + one_if(opens_tool(event, tool))) as u64,
        tool_finishes: (before.tool_finishes + one_if(finishes_tool(event, tool))) as u64,
        text: AgentTextOutputTotals {
            deltas: (before.text.deltas + one_if(event is Text)) as u64,
            finished: (before.text.finished + one_if(event is Message && open)) as u64,
            open_bytes: match event {
                AgentOutputEvent::Text { bytes, .. } => (before.text.open_bytes + bytes) as u32,
                AgentOutputEvent::Message { .. } => 0,
                _ => before.text.open_bytes,
            },
        },
    }
}

pub open spec fn advanced(
    position: AgentOutputPosition, row: AgentOutputRow<'_>, tool: AgentOutputTool<'_>,
) -> AgentOutputPosition {
    AgentOutputPosition {
        turn_sequence: position.turn_sequence,
        through_sequence: row.sequence,
        changes: (position.changes + one_if(counts_change(row.event, tool))) as u64,
        totals: counted(position.totals, row.event, tool),
    }
}

/// The tool keeps its start and first terminal reference. Only later output moves its output reference.
pub open spec fn tool_stepped(row: AgentOutputRow<'_>, tool: AgentOutputTool<'_>, step: AgentOutputStep<'_>) -> bool {
    match (row.event, tool) {
        (AgentOutputEvent::ToolStarted { status, .. }, AgentOutputTool::Absent) => step.tool matches Some(kept)
            && kept.call_id@ == named_call(row.event)->0
            && kept.start_sequence == row.sequence && kept.output_sequence is None
            && kept.terminal_sequence == (if finished_status(status) { Some(row.sequence) } else { None }),
        (AgentOutputEvent::ToolUpdated { output, .. }, AgentOutputTool::Stored(stored)) => step.tool matches Some(kept)
            && kept.call_id@ == stored.call_id@ && step.item_ordinal == stored.item_ordinal
            && kept.start_sequence == stored.start_sequence
            && kept.output_sequence == (if output { Some(row.sequence) } else { stored.output_sequence })
            && kept.terminal_sequence == (if finishes_tool(row.event, tool) { Some(row.sequence) } else { stored.terminal_sequence }),
        (AgentOutputEvent::ToolOutput { .. }, AgentOutputTool::Stored(stored)) => step.tool matches Some(kept)
            && kept.call_id@ == stored.call_id@ && step.item_ordinal == stored.item_ordinal
            && kept.start_sequence == stored.start_sequence
            && kept.output_sequence == Some(row.sequence)
            && kept.terminal_sequence == stored.terminal_sequence,
        _ => step.tool is None,
    }
}

pub open spec fn observe_output_rule(
    position: AgentOutputPosition, row: AgentOutputRow<'_>, tool: AgentOutputTool<'_>,
    result: Result<AgentOutputStep<'_>, AgentOutputRefusal>,
) -> bool {
    &&& result is Ok <==> {
        &&& index_sound(position)
        &&& row.same_agent && row.sequence == position.through_sequence + 1 && !(row.event is TurnStarted)
        &&& lookup_certified(position, row.event, tool) && extent_fits(position.totals, row.event, tool)
        &&& index_sound(advanced(position, row, tool))
    }
    &&& result matches Ok(step) ==> {
        &&& step.next == advanced(position, row, tool)
        &&& step.changed == counts_change(row.event, tool)
        &&& row.event is Text || row.event is Message ==> step.message_ordinal == Some(position.totals.messages)
            && step.item_ordinal == current_item(position.totals)
        &&& !(row.event is Text || row.event is Message) ==> step.message_ordinal is None
        &&& opens_tool(row.event, tool) ==> step.item_ordinal == position.totals.items
        &&& tool_stepped(row, tool, step)
    }
}

}
