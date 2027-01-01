//! Count attributable durable progress while omitting prompt and output text.

use std::collections::BTreeSet;

use layer2_core::{ids::AgentCommandId, seconds_from_rfc3339};
use mongodb::bson::{doc, Document};

use super::{
    positive,
    rules::{
        progress_hold_name, progress_quiet, progress_start, progress_step, progress_text,
        ProgressHold, ProgressRow, ProgressState, ProgressText, ToolChange,
    },
    ScanError,
};

pub const MAX_ROWS: u64 = 128;

// formal: core — Return the size of the row, its numbers and the six bounded texts, never the output. | BSON | MongoDB evaluates the projection before it sends the row. | stale_turns::rules::progress_text
pub fn projection() -> Document {
    doc! {
        "_id": 0,
        "proof_bytes": {"$bsonSize": "$$ROOT"},
        "seq": 1,
        "at": bounded_text(ProgressText::At),
        "kind": bounded_text(ProgressText::Kind),
        "turn": "$record.kind.turn_sequence",
        "origin": bounded_text(ProgressText::Origin),
        "call": bounded_text(ProgressText::Call),
        "status": bounded_text(ProgressText::Status),
        "approval": bounded_text(ProgressText::Approval),
    }
}

// formal: core — Return a stored value only when it is a text within its size, and null otherwise. | BSON | MongoDB tests the type before it measures the text. | stale_turns::rules::progress_text
fn bounded_text(field: ProgressText) -> Document {
    let gate = progress_text(field);
    doc! {"$cond": [
        {(gate.same): [{(gate.type_of): gate.path}, gate.text]},
        {"$cond": [{(gate.within): [{(gate.size): gate.path}, gate.max_bytes]}, gate.path, null]},
        null,
    ]}
}

pub struct Progress {
    state: ProgressState,
    origin: String,
    tools: BTreeSet<String>,
}

impl Progress {
    // formal: core — Start before the first row of the turn with the origin of its command. | standard text and set | No tool runs yet. | stale_turns::rules::progress_start
    pub fn new(turn: u64, command: &AgentCommandId) -> Self {
        Self {
            state: progress_start(turn),
            origin: ["command:", command.as_str()].concat(),
            tools: BTreeSet::new(),
        }
    }

    // formal: core — Apply the next stored row to the turn and to its running tools. | BSON, the time parser and the standard set | A missing or foreign field is absent. The set gains or loses exactly the named call. | stale_turns::rules::progress_step
    pub fn observe(&mut self, row: &Document) -> Result<(), ScanError> {
        let fields = ProgressRow {
            seq: positive(row, "seq"),
            kind: row.get_str("kind").ok(),
            at: row.get_str("at").ok().and_then(seconds_from_rfc3339),
            turn: positive(row, "turn"),
            origin: row.get_str("origin").ok(),
            call: row.get_str("call").ok(),
            status: row.get_str("status").ok(),
        };
        let (state, tool) =
            progress_step(self.state, &self.origin, fields).ok_or(ScanError::Invalid)?;
        match tool {
            ToolChange::Keep => {}
            ToolChange::Start(call) => {
                self.tools.insert(call.to_owned());
            }
            ToolChange::Finish(call) => {
                self.tools.remove(call);
            }
        }
        self.state = state;
        Ok(())
    }

    // formal: core — Give the reason that holds a turn its public name. | stale_turns::rules::progress_hold_name
    pub fn finish(self, head: u64, now: u64) -> Result<u64, &'static str> {
        match self.quiet(head, now) {
            Ok(seconds) => Ok(seconds),
            Err(hold) => Err(progress_hold_name(hold)),
        }
    }

    // formal: core — Return the quiet time of a completely read turn or the reason that holds it. | standard set | Pass the number of running tools. | stale_turns::rules::progress_quiet
    fn quiet(&self, head: u64, now: u64) -> Result<u64, ProgressHold> {
        progress_quiet(self.state, head, self.tools.len(), now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = "2026-01-01T00:00:00Z";
    const LATER: &str = "2026-01-01T00:14:00Z";
    const NOW: &str = "2026-01-01T00:16:00Z";

    fn progress() -> Progress {
        let mut progress = Progress::new(2, &AgentCommandId("cmd_example".into()));
        progress
            .observe(&doc! {
                "seq": 2, "at": START, "kind": "turn_started",
                "turn": 2, "origin": "command:cmd_example",
            })
            .unwrap();
        progress
    }

    #[test]
    fn stale_turn_progress_counts_output_but_ignores_unrelated_usage() {
        let now = seconds_from_rfc3339(NOW).unwrap();
        let mut progress = progress();
        progress
            .observe(&doc! {"seq": 3, "at": LATER, "kind": "usage_updated"})
            .unwrap();
        assert_eq!(progress.finish(3, now), Ok(960));
        let mut progress = self::progress();
        progress
            .observe(&doc! {"seq": 3, "at": LATER, "kind": "agent_message"})
            .unwrap();
        assert_eq!(progress.finish(3, now), Ok(120));
    }

    #[test]
    fn stale_turn_progress_holds_tools_and_preserves_a_canonical_result() {
        let now = seconds_from_rfc3339(NOW).unwrap();
        let started = doc! {
            "seq": 3, "at": START, "kind": "tool_call_started",
            "call": "example", "status": "in_progress",
        };
        let mut waiting = progress();
        waiting.observe(&started).unwrap();
        assert_eq!(waiting.finish(3, now), Err("tool_active"));
        let mut completed = progress();
        completed.observe(&started).unwrap();
        completed
            .observe(&doc! {
                "seq": 4, "at": LATER, "kind": "turn_failed", "turn": 2,
            })
            .unwrap();
        assert_eq!(completed.finish(4, now), Err("canonical_result"));
    }

    #[test]
    fn stale_turn_progress_holds_incomplete_history() {
        let now = seconds_from_rfc3339(NOW).unwrap();
        assert_eq!(progress().finish(3, now), Err("history_unavailable"));
    }
}
