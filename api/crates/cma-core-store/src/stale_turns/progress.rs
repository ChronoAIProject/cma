//! Count attributable durable progress while omitting prompt and output text.

use std::collections::BTreeSet;

use layer2_core::{ids::AgentCommandId, seconds_from_rfc3339};
use mongodb::bson::{doc, Document};

use super::{
    positive,
    rules::{
        progress_hold_name, progress_quiet, progress_step, ProgressRow, ProgressState, ToolChange,
    },
    ScanError,
};

pub const MAX_ROWS: u64 = 128;

// formal: no decision — Name the size and the bounded scalar fields that one progress row returns.
pub fn projection() -> Document {
    doc! {
        "_id": 0,
        "proof_bytes": {"$bsonSize": "$$ROOT"},
        "seq": 1,
        "at": bounded_string("$record.appended_at", 64),
        "kind": bounded_string("$record.kind.type", 64),
        "turn": "$record.kind.turn_sequence",
        "origin": bounded_string("$record.kind.origin_key", 256),
        "call": bounded_string("$record.kind.call_id", 256),
        "status": bounded_string("$record.kind.status", 64),
        "approval": bounded_string("$record.kind.approval_id", 256),
    }
}

// formal: no decision — Build the MongoDB expression that returns one text only up to the supplied size.
fn bounded_string(path: &str, max_bytes: i32) -> Document {
    doc! {"$cond": [
        {"$eq": [{"$type": path}, "string"]},
        {"$cond": [{"$lte": [{"$strLenBytes": path}, max_bytes]}, path, null]},
        null,
    ]}
}

pub struct Progress {
    state: ProgressState,
    origin: String,
    tools: BTreeSet<String>,
}

impl Progress {
    // formal: no decision — Start before the first row of the turn with the origin of its command.
    pub fn new(turn: u64, command: &AgentCommandId) -> Self {
        Self {
            state: ProgressState {
                turn,
                next: turn,
                latest_at: 0,
                hold: None,
            },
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

    // formal: core — Return the quiet time of a completely read turn or the public reason that holds it. | standard set | Pass the number of running tools. | stale_turns::rules::progress_quiet
    pub fn finish(self, head: u64, now: u64) -> Result<u64, &'static str> {
        progress_quiet(self.state, head, self.tools.len(), now).map_err(progress_hold_name)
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
