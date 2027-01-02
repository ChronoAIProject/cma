use cma_conversation_domain::agent_output_index::{
    AgentOutputChange, AgentOutputDelta, AgentOutputEvent, AgentOutputRecord, AgentOutputTool,
    AgentOutputTotals, AgentTextOutputTotals, AgentToolOutputState, AgentTurnOutputIndex,
    MAX_DURABLE_AGENT_MESSAGE_BYTES,
};
use cma_types::AgentId;

struct Row(AgentId, u64, AgentOutputEvent<'static>);

impl AgentOutputRecord for Row {
    fn agent_id(&self) -> &AgentId {
        &self.0
    }

    fn sequence(&self) -> u64 {
        self.1
    }

    fn output(&self) -> AgentOutputEvent<'_> {
        self.2
    }
}

fn row(sequence: u64, event: AgentOutputEvent<'static>) -> Row {
    Row(AgentId("agt_index".into()), sequence, event)
}

fn index(turn_sequence: u64) -> AgentTurnOutputIndex {
    AgentTurnOutputIndex::start(&row(
        turn_sequence,
        AgentOutputEvent::TurnStarted { turn_sequence },
    ))
    .unwrap()
}

fn text(offset: u32, bytes: usize) -> AgentOutputEvent<'static> {
    AgentOutputEvent::Text { offset, bytes }
}

fn started(status: &'static str) -> AgentOutputEvent<'static> {
    AgentOutputEvent::ToolStarted {
        call_id: "tool",
        status,
    }
}

fn updated(status: &'static str, output: bool) -> AgentOutputEvent<'static> {
    AgentOutputEvent::ToolUpdated {
        call_id: "tool",
        status,
        output,
    }
}

/// Observe the next row and require that a refusal leaves the index unchanged.
fn next(
    index: &mut AgentTurnOutputIndex,
    event: AgentOutputEvent<'static>,
    tool: AgentOutputTool<'_>,
) -> Result<AgentOutputDelta, String> {
    let before = index.clone();
    let result = index.observe(&row(before.through_sequence + 1, event), tool);
    if result.is_err() {
        assert_eq!(*index, before);
    }
    result
}

fn refusal(result: Result<AgentOutputDelta, String>) -> String {
    result.err().expect("the row must be refused")
}

#[test]
fn empty_text_totals_stay_out_of_stored_records() {
    let mut totals = AgentOutputTotals::default();
    assert!(serde_json::to_value(totals).unwrap().get("text").is_none());
    for text in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
        totals.text = AgentTextOutputTotals {
            deltas: text.0,
            finished: text.1,
            open_bytes: text.2,
        };
        let stored = serde_json::to_value(totals).unwrap();
        assert!(stored.get("text").is_some());
        assert_eq!(
            serde_json::from_value::<AgentOutputTotals>(stored).unwrap(),
            totals
        );
    }
}

#[test]
fn text_stays_one_open_message_until_its_final_entry() {
    let mut state = index(1);
    let first = next(&mut state, text(0, 4), AgentOutputTool::None).unwrap();
    let second = next(&mut state, text(4, 2), AgentOutputTool::None).unwrap();
    for (delta, ordinal) in [(&first, 0), (&second, 1)] {
        let change = delta.change.as_ref().unwrap();
        assert_eq!(
            (change.ordinal, change.item_ordinal, change.message_ordinal),
            (ordinal, 0, Some(0))
        );
        assert!(change.valid_message_change());
    }
    assert!(state.totals.text.is_open());
    assert_eq!(
        refusal(next(&mut state, text(5, 1), AgentOutputTool::None)),
        "output text suffix is not contiguous"
    );
    assert_eq!(
        refusal(next(&mut state, text(6, 0), AgentOutputTool::None)),
        "output text suffix is not contiguous"
    );
    assert_eq!(
        refusal(next(
            &mut state,
            text(6, MAX_DURABLE_AGENT_MESSAGE_BYTES + 1),
            AgentOutputTool::None
        )),
        "output text suffix exceeds the message bound"
    );
    assert_eq!(
        refusal(next(
            &mut state,
            text(6, MAX_DURABLE_AGENT_MESSAGE_BYTES - 5),
            AgentOutputTool::None
        )),
        "output counters do not describe a valid source interval"
    );
    assert_eq!(
        refusal(next(
            &mut state,
            started("in_progress"),
            AgentOutputTool::Absent
        )),
        "tool item begins before the assistant message closes"
    );
    assert_eq!(
        refusal(next(
            &mut state,
            AgentOutputEvent::Message { bytes: 5 },
            AgentOutputTool::None
        )),
        "final message differs from its published extent"
    );
    let last = next(
        &mut state,
        AgentOutputEvent::Message { bytes: 6 },
        AgentOutputTool::None,
    )
    .unwrap();
    let change = last.change.unwrap();
    assert_eq!((change.item_ordinal, change.message_ordinal), (0, Some(0)));
    assert!(change.valid_message_change());
    assert!(!state.totals.text.is_open());
    assert_eq!((state.totals.items, state.totals.nonempty_messages), (1, 1));
    let empty = next(
        &mut state,
        AgentOutputEvent::Message { bytes: 0 },
        AgentOutputTool::None,
    )
    .unwrap();
    assert!(empty.change.unwrap().valid_message_change());
    assert_eq!((state.totals.items, state.totals.nonempty_messages), (2, 1));
}

#[test]
fn counters_describe_only_their_own_interval() {
    let whole = AgentOutputTotals {
        items: 3,
        messages: 1,
        nonempty_messages: 1,
        tool_starts: 1,
        tool_finishes: 1,
        text: AgentTextOutputTotals {
            deltas: 2,
            finished: 1,
            open_bytes: MAX_DURABLE_AGENT_MESSAGE_BYTES as u32,
        },
    };
    assert_eq!(whole.validate(3), Ok(()));
    assert_eq!(whole.validate((1 << 53) - 1), Ok(()));
    let invalid = "output counters do not describe a valid source interval";
    for through in [0, 2, 1 << 53, u64::MAX] {
        assert_eq!(whole.validate(through).unwrap_err(), invalid);
    }
    let changes: [fn(&mut AgentOutputTotals); 7] = [
        |totals| totals.items = 2,
        |totals| totals.nonempty_messages = 2,
        |totals| totals.tool_finishes = 2,
        |totals| totals.text.deltas = 10,
        |totals| totals.text.finished = 2,
        |totals| totals.text.deltas = 1,
        |totals| totals.text.open_bytes += 1,
    ];
    for change in changes {
        let mut totals = whole;
        change(&mut totals);
        assert_eq!(totals.validate(9).unwrap_err(), invalid);
    }
    for (messages, tool_starts) in [(u64::MAX, 1), (u64::MAX - 1, 1)] {
        let mut totals = whole;
        totals.messages = messages;
        totals.tool_starts = tool_starts;
        assert_eq!(totals.validate(9).unwrap_err(), "output count overflow");
    }
}

#[test]
fn changes_fit_between_the_items_and_the_turn_rows() {
    let mut state = index(4);
    next(&mut state, text(0, 1), AgentOutputTool::None).unwrap();
    next(&mut state, AgentOutputEvent::Other, AgentOutputTool::None).unwrap();
    assert_eq!((state.changes, state.through_sequence), (1, 6));
    assert_eq!(state.validate(), Ok(()));
    let changes: [fn(&mut AgentTurnOutputIndex); 4] = [
        |state| state.turn_sequence = 0,
        |state| state.turn_sequence = 7,
        |state| state.changes = 0,
        |state| state.changes = 3,
    ];
    for change in changes {
        let mut state = state.clone();
        change(&mut state);
        assert_eq!(
            state.validate().unwrap_err(),
            "output index does not cover its turn interval"
        );
        assert!(next(&mut state, AgentOutputEvent::Other, AgentOutputTool::None).is_err());
    }
}

#[test]
fn a_message_change_extends_or_closes_one_message() {
    let mut state = index(1);
    let text = next(&mut state, text(0, 4), AgentOutputTool::None).unwrap();
    let closed = next(
        &mut state,
        AgentOutputEvent::Message { bytes: 4 },
        AgentOutputTool::None,
    )
    .unwrap();
    let (text, closed) = (text.change.unwrap(), closed.change.unwrap());
    let edits: [fn(&mut AgentOutputChange); 7] = [
        |change| change.message_ordinal = None,
        |change| change.message_ordinal = Some(1),
        |change| change.item_ordinal += 1,
        |change| change.after.items += 1,
        |change| change.after.tool_starts += 1,
        |change| change.after.text.deltas += 2,
        |change| change.after.text.finished += 1,
    ];
    for change in [&text, &closed] {
        assert!(change.valid_message_change());
        for edit in edits {
            let mut edited = change.clone();
            edit(&mut edited);
            assert!(!edited.valid_message_change());
        }
    }
    let mut lost = closed.clone();
    lost.after.nonempty_messages = 0;
    assert!(!lost.valid_message_change());
    let mut wide = closed;
    wide.before.messages = u64::MAX;
    wide.message_ordinal = Some(u64::MAX);
    wide.after.messages = 0;
    assert!(!wide.valid_message_change());
}

#[test]
fn an_index_begins_at_its_own_turn_start() {
    let largest = (1 << 53) - 1;
    for sequence in [1, 7, largest] {
        let state = index(sequence);
        assert_eq!(
            (state.turn_sequence, state.through_sequence, state.changes),
            (sequence, sequence, 0)
        );
        assert_eq!(state.totals, AgentOutputTotals::default());
    }
    for (sequence, event) in [
        (0, AgentOutputEvent::TurnStarted { turn_sequence: 0 }),
        (5, AgentOutputEvent::TurnStarted { turn_sequence: 4 }),
        (
            largest + 1,
            AgentOutputEvent::TurnStarted {
                turn_sequence: largest + 1,
            },
        ),
        (5, AgentOutputEvent::Message { bytes: 1 }),
        (5, AgentOutputEvent::Other),
    ] {
        assert_eq!(
            AgentTurnOutputIndex::start(&row(sequence, event)).unwrap_err(),
            "output index must begin at an original turn start"
        );
    }
}

#[test]
fn only_the_next_row_of_the_same_turn_is_indexed() {
    let mut state = index(1);
    let before = state.clone();
    let mut foreign = row(2, AgentOutputEvent::Other);
    foreign.0 = AgentId("agt_other".into());
    for wrong in [
        foreign,
        row(1, AgentOutputEvent::Other),
        row(3, AgentOutputEvent::Other),
        row(2, AgentOutputEvent::TurnStarted { turn_sequence: 2 }),
    ] {
        assert_eq!(
            refusal(state.observe(&wrong, AgentOutputTool::None)),
            "output index source is not the next row in this turn"
        );
        assert_eq!(state, before);
    }
    let mut last = index((1 << 53) - 1);
    assert!(next(&mut last, AgentOutputEvent::Other, AgentOutputTool::None).is_err());
}

#[test]
fn a_stored_tool_belongs_to_the_call_and_the_indexed_rows() {
    let mut state = index(1);
    let tool = next(&mut state, started("in_progress"), AgentOutputTool::Absent)
        .unwrap()
        .tool
        .unwrap();
    let edits: [fn(&mut AgentToolOutputState); 8] = [
        |tool| tool.call_id.push('x'),
        |tool| tool.turn_sequence = 2,
        |tool| tool.item_ordinal = 1,
        |tool| tool.start_sequence = 1,
        |tool| tool.start_sequence = 3,
        |tool| tool.output_sequence = Some(2),
        |tool| tool.output_sequence = Some(3),
        |tool| tool.terminal_sequence = Some(1),
    ];
    for edit in edits {
        let mut wrong = tool.clone();
        edit(&mut wrong);
        assert_eq!(
            refusal(next(
                &mut state,
                updated("completed", true),
                AgentOutputTool::Stored(&wrong)
            )),
            "indexed tool state does not match its source interval"
        );
    }
    let unanswered = "output tool lookup has no certified presence or absence";
    assert_eq!(
        refusal(next(
            &mut state,
            updated("completed", true),
            AgentOutputTool::None
        )),
        unanswered
    );
    assert_eq!(
        refusal(next(
            &mut state,
            AgentOutputEvent::Message { bytes: 1 },
            AgentOutputTool::Absent
        )),
        unanswered
    );
    let unknown = next(
        &mut state,
        updated("completed", true),
        AgentOutputTool::Absent,
    )
    .unwrap();
    assert!(unknown.change.is_none() && unknown.tool.is_none());
}

#[test]
fn a_tool_keeps_its_first_terminal_reference() {
    let mut state = index(1);
    let mut tool = next(&mut state, started("in_progress"), AgentOutputTool::Absent)
        .unwrap()
        .tool
        .unwrap();
    for (event, output, terminal, changed) in [
        (updated("Completed", false), None, None, false),
        (updated("in_progress", true), Some(4), None, false),
        (updated("failed", false), Some(4), Some(5), true),
        (updated("completed", true), Some(6), Some(5), false),
        (
            AgentOutputEvent::ToolOutput { call_id: "tool" },
            Some(7),
            Some(5),
            false,
        ),
    ] {
        let delta = next(&mut state, event, AgentOutputTool::Stored(&tool)).unwrap();
        assert_eq!(delta.change.is_some(), changed);
        tool = delta.tool.unwrap();
        assert_eq!(
            (
                tool.start_sequence,
                tool.item_ordinal,
                tool.output_sequence,
                tool.terminal_sequence
            ),
            (2, 0, output, terminal)
        );
    }
    let repeated = next(
        &mut state,
        started("completed"),
        AgentOutputTool::Stored(&tool),
    )
    .unwrap();
    assert!(repeated.change.is_none() && repeated.tool.is_none());
    assert_eq!(
        (state.totals.tool_starts, state.totals.tool_finishes),
        (1, 1)
    );
    let mut stored = serde_json::to_value(&tool).unwrap();
    stored.as_object_mut().unwrap().remove("terminal_sequence");
    assert!(serde_json::from_value::<AgentToolOutputState>(stored).is_err());
}

#[test]
fn only_a_tool_call_supplies_its_original_lookup() {
    use cma_conversation_domain::agent_output_index::supplied_tool;

    let tool = AgentToolOutputState {
        call_id: "original-call".into(),
        turn_sequence: 4,
        item_ordinal: 2,
        start_sequence: 5,
        output_sequence: Some(6),
        terminal_sequence: None,
    };
    assert!(matches!(supplied_tool(None, None), AgentOutputTool::None));
    assert!(matches!(
        supplied_tool(None, Some(&tool)),
        AgentOutputTool::None
    ));
    assert!(matches!(
        supplied_tool(Some("observed-call"), None),
        AgentOutputTool::Absent
    ));
    let AgentOutputTool::Stored(original) = supplied_tool(Some("observed-call"), Some(&tool)) else {
        panic!("the tool-call row must supply the actual stored state");
    };
    assert!(std::ptr::eq(original, &tool));
}
