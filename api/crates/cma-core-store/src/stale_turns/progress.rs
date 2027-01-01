//! Read the log of one turn without its prompt and output text, and go on with it in a later check.

use layer2_core::{ids::AgentCommandId, seconds_from_rfc3339, AgentId};
use mongodb::bson::{doc, Document, RawDocumentBuf};

use super::{
    positive,
    rules::{
        check_rest, history_page, history_settles, holding_work, progress_hold_name,
        progress_quiet, progress_start, progress_step, progress_text, same_turn, work_after,
        HistoryPage, OpenWork, ProgressRow, ProgressState, ProgressText, TurnKey,
    },
    ScanError,
};

/// What a check may read in every round of the sweep.
const ORDINARY: u32 = 1024 * 1024;

// formal: core — Name the numbers of a row and the six bounded texts, never the output. | BSON | MongoDB evaluates the fields before it sends them. | stale_turns::rules::progress_text
pub fn fields() -> Document {
    doc! {
        "_id": 0,
        "seq": number("$seq"),
        "at": bounded_text(ProgressText::At),
        "kind": bounded_text(ProgressText::Kind),
        "turn": number("$record.kind.turn_sequence"),
        "origin": bounded_text(ProgressText::Origin),
        "call": bounded_text(ProgressText::Call),
        "status": bounded_text(ProgressText::Status),
        "approval": bounded_text(ProgressText::Approval),
    }
}

// formal: no decision — Return a stored value only when MongoDB finds a number, and null otherwise.
fn number(path: &str) -> Document {
    doc! {"$cond": [{"$isNumber": path}, path, null]}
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

/// What the checks of one turn have read of its log. Nothing changes a stored row, so a later check
/// goes on after the last one.
#[derive(Clone, Debug)]
pub struct TurnReading {
    agent: AgentId,
    command: AgentCommandId,
    origin: String,
    state: ProgressState,
    tools: Vec<String>,
    approvals: Vec<String>,
    /// What the current check has read of the database.
    bytes: u64,
}

impl TurnReading {
    // formal: core — Start before the first row of the turn with the origin of its command. | standard text | Nothing is open yet. | stale_turns::rules::progress_start
    pub fn new(agent: &AgentId, turn: u64, command: &AgentCommandId) -> Self {
        Self {
            agent: agent.clone(),
            command: command.clone(),
            origin: ["command:", command.as_str()].concat(),
            state: progress_start(turn),
            tools: Vec::new(),
            approvals: Vec::new(),
            bytes: 0,
        }
    }

    // formal: no decision — Name the turn that was read.
    fn key(&self) -> TurnKey<'_> {
        TurnKey {
            agent: self.agent.as_str(),
            command: self.command.as_str(),
            turn: self.state.turn,
        }
    }

    // formal: no decision — Count what is still open after the last row.
    fn open(&self) -> OpenWork {
        OpenWork {
            tools: self.tools.len(),
            approvals: self.approvals.len(),
        }
    }

    /// Whether these rows belong to the turn that is asked about.
    // formal: core — Compare the turn that was read with the asked one. | domain identities | Each identity is passed as its text. | stale_turns::rules::same_turn
    pub fn is_of(&self, asked: TurnKey<'_>) -> bool {
        same_turn(self.key(), asked)
    }

    /// Whether the whole turn was read up to this head and may be ended.
    // formal: core — Accept the reading only for its own turn, up to the head, without an end, a gap or an open approval. | domain identities | Each identity is passed as its text. | stale_turns::rules::history_settles
    pub fn settles(&self, asked: TurnKey<'_>, head: u64) -> bool {
        history_settles(self.key(), self.state, self.open(), asked, head)
    }

    /// The next rows up to the head. `from` is the first row of the page before.
    // formal: core — Ask for the rows after the last one that was read. | standard list | A page that brought no row ends the reading. | stale_turns::rules::history_page
    pub fn next_page(&self, from: Option<i64>, head: u64) -> Option<HistoryPage> {
        history_page(from, self.state.next, head)
    }

    // formal: blocked — Count the stored size of a row before it is decoded. | BSON decoder | The driver gives the bytes of the row. | stale_turns::a_check_counts_every_row_that_it_reads
    pub fn take(&mut self, row: RawDocumentBuf) -> Result<Document, ScanError> {
        self.bytes = self.bytes.saturating_add(row.as_bytes().len() as u64);
        Document::try_from(row).map_err(|_| ScanError::Invalid)
    }

    /// End a check, and say how many of the next rounds leave this turn out.
    // formal: core — Compare what this check read with an ordinary check, and count the next one from zero. | standard integer conversion | A size above the type counts as its largest value. | stale_turns::rules::check_rest
    pub fn rest(&mut self) -> u32 {
        let read = u32::try_from(std::mem::take(&mut self.bytes)).unwrap_or(u32::MAX);
        check_rest(read, ORDINARY)
    }

    // formal: core — Apply the next stored row to the turn and to its open work. | BSON and the time parser | A missing or foreign field is absent. Also decided by stale_turns::rules::work_after. | stale_turns::rules::progress_step
    pub fn observe(&mut self, row: &Document) -> Result<(), ScanError> {
        let fields = ProgressRow {
            seq: positive(row, "seq"),
            kind: row.get_str("kind").ok(),
            at: row.get_str("at").ok().and_then(seconds_from_rfc3339),
            turn: positive(row, "turn"),
            origin: row.get_str("origin").ok(),
            call: row.get_str("call").ok(),
            status: row.get_str("status").ok(),
            approval: row.get_str("approval").ok(),
        };
        let (state, change) =
            progress_step(self.state, &self.origin, fields).ok_or(ScanError::Invalid)?;
        work_after(&mut self.tools, &mut self.approvals, change);
        self.state = state;
        Ok(())
    }

    // formal: core — Return the quiet time of a completely read turn, or the public name of what holds it. | standard list | Pass the number of running tools and open approvals. Also decided by stale_turns::rules::holding_work, stale_turns::rules::progress_hold_name. | stale_turns::rules::progress_quiet
    pub fn finish(&self, head: u64, now: u64, stop_requested: bool) -> Result<u64, &'static str> {
        let holds = holding_work(self.open(), stop_requested);
        progress_quiet(self.state, head, holds, now).map_err(progress_hold_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = "2026-01-01T00:00:00Z";
    const LATER: &str = "2026-01-01T00:14:00Z";
    const NOW: &str = "2026-01-01T00:16:00Z";

    fn progress() -> TurnReading {
        let mut progress = TurnReading::new(
            &AgentId("agt_example".into()),
            2,
            &AgentCommandId("cmd_example".into()),
        );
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
        assert_eq!(progress.finish(3, now, false), Ok(960));
        let mut progress = self::progress();
        progress
            .observe(&doc! {"seq": 3, "at": LATER, "kind": "agent_message"})
            .unwrap();
        assert_eq!(progress.finish(3, now, false), Ok(120));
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
        assert_eq!(waiting.finish(3, now, false), Err("tool_active"));
        // The owner has asked for a Stop, so the proof of the runtime decides.
        assert_eq!(waiting.finish(3, now, true), Ok(960));
        let mut completed = progress();
        completed.observe(&started).unwrap();
        completed
            .observe(&doc! {
                "seq": 4, "at": LATER, "kind": "turn_failed", "turn": 2,
            })
            .unwrap();
        assert_eq!(completed.finish(4, now, true), Err("canonical_result"));
    }

    #[test]
    fn stale_turn_progress_holds_incomplete_history() {
        let now = seconds_from_rfc3339(NOW).unwrap();
        assert_eq!(progress().finish(3, now, true), Err("history_unavailable"));
    }
}
