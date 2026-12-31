use super::agent_log::{entry, Entry};
use cma_conversation_domain::agent_log_event::AgentLogEvent;
use cma_conversation_domain::suggestions::{
    work_from_turn, AgentStanding, AnswerScope, LatestOperation, SuggestedReplySet,
    SuggestionFailure, SuggestionObservation, SuggestionOutcome, SuggestionRecord,
    SuggestionSource, SuggestionStatus, SuggestionUsage, SuggestionWork, STRATEGY_VERSION,
};
use cma_types::{AgentId, SubjectId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Scope {
    turn_sequence: u64,
    answer_sequence: u64,
}

impl AnswerScope for Scope {
    fn of(turn_sequence: u64, answer_sequence: u64) -> Self {
        Self {
            turn_sequence,
            answer_sequence,
        }
    }

    fn turn_sequence(&self) -> u64 {
        self.turn_sequence
    }
}

#[derive(Clone)]
struct Said {
    entry: Entry,
    text: String,
    opens: bool,
}

impl cma_conversation_domain::agent_log_event::AgentLogRecord for Said {
    fn agent_id(&self) -> &AgentId {
        &self.entry.agent
    }

    fn sequence(&self) -> u64 {
        self.entry.sequence
    }

    fn appended_at(&self) -> &str {
        &self.entry.at
    }

    fn event(&self) -> AgentLogEvent<'_> {
        self.entry.event
    }
}

impl SuggestionRecord for Said {
    fn text(&self) -> &str {
        &self.text
    }

    fn opens_conversation(&self) -> bool {
        self.opens
    }
}

fn said(sequence: u64, event: AgentLogEvent<'static>, text: &str) -> Said {
    Said {
        entry: entry(sequence, event),
        text: text.into(),
        opens: false,
    }
}

fn agent() -> AgentId {
    AgentId("agt_log".into())
}

/// A turn that starts at 7 with two owner messages and two Agent messages.
fn turn() -> Vec<Said> {
    use AgentLogEvent::{AgentMessage, OwnerMessage, ToolCallStarted, TurnCompleted, TurnStarted};
    vec![
        said(7, TurnStarted { turn_sequence: 7 }, ""),
        said(8, OwnerMessage, "Compare options"),
        said(9, AgentMessage, "Working on it"),
        said(10, OwnerMessage, "by cost"),
        said(11, ToolCallStarted, ""),
        said(12, AgentMessage, "Option B is cheaper"),
        said(13, TurnCompleted { turn_sequence: 7 }, ""),
    ]
}

fn read_as(agent: &AgentId, same_owner: bool, entries: &[Said]) -> Option<SuggestionWork<Scope>> {
    let owner = SubjectId::new("owner");
    work_from_turn(
        &owner,
        agent,
        same_owner,
        entries,
        "authority".into(),
        1_000,
    )
}

fn read(entries: &[Said]) -> Option<SuggestionWork<Scope>> {
    read_as(&agent(), true, entries)
}

fn work() -> SuggestionWork<Scope> {
    read(&turn()).unwrap()
}

struct Outcome(SuggestionStatus, Option<SuggestedReplySet<Scope>>);

impl SuggestionOutcome<Scope> for Outcome {
    fn into_parts(
        self,
    ) -> (
        SuggestionStatus,
        Option<SuggestedReplySet<Scope>>,
        SuggestionObservation,
    ) {
        let observation = SuggestionObservation {
            elapsed_ms: 5,
            usage: SuggestionUsage::default(),
            failure: None,
        };
        (self.0, self.1, observation)
    }
}

fn set() -> SuggestedReplySet<Scope> {
    SuggestedReplySet {
        id: "suggestion".into(),
        viewer_id: "owner".into(),
        agent_id: "agt_log".into(),
        answer_id: "event:12".into(),
        scope: Scope::of(7, 12),
        source: SuggestionSource {
            kind: "generated".into(),
            version: STRATEGY_VERSION.into(),
        },
        items: Vec::new(),
    }
}

#[test]
fn suggestions_follow_one_complete_turn_of_the_owner() {
    let source = read(&turn()).unwrap();
    assert_eq!(source.context.goal, "Compare options\nby cost");
    assert_eq!(source.context.answer, "Option B is cheaper");
    assert_eq!(
        (
            source.scope.turn_sequence,
            source.scope.answer_sequence,
            source.completed_sequence
        ),
        (7, 12, 13)
    );
    assert_eq!(read_as(&agent(), false, &turn()), None);
    assert_eq!(read_as(&AgentId("agt_other".into()), true, &turn()), None);
    assert_eq!(read(&[]), None);
    let edits: [fn(&mut Vec<Said>); 8] = [
        |rows| drop(rows.remove(0)),
        |rows| drop(rows.pop()),
        |rows| drop(rows.remove(4)),
        |rows| rows[4].entry.event = AgentLogEvent::ConversationGap,
        |rows| rows[4].entry.event = AgentLogEvent::TurnFailed { turn_sequence: 7 },
        |rows| rows[4].entry.event = AgentLogEvent::TurnStarted { turn_sequence: 11 },
        |rows| rows[6].entry.event = AgentLogEvent::TurnCompleted { turn_sequence: 6 },
        |rows| rows[2].entry.agent = AgentId("agt_other".into()),
    ];
    for edit in edits {
        let mut rows = turn();
        edit(&mut rows);
        assert_eq!(read(&rows), None);
    }
    let mut long = turn();
    long.pop();
    for sequence in 13..134 {
        long.push(said(sequence, AgentLogEvent::Other, ""));
    }
    long.push(said(
        134,
        AgentLogEvent::TurnCompleted { turn_sequence: 7 },
        "",
    ));
    assert_eq!(long.len(), 128);
    assert!(read(&long).is_some());
    long.insert(127, said(134, AgentLogEvent::Other, ""));
    long[128].entry.sequence = 135;
    assert_eq!(read(&long), None);
}

#[test]
fn suggestions_need_a_bounded_goal_and_a_final_answer() {
    let with = |index: usize, text: String| {
        let mut rows = turn();
        rows[index].text = text;
        read(&rows)
    };
    assert!(with(5, "a".repeat(8192)).is_some());
    assert_eq!(with(5, "a".repeat(8193)), None);
    assert_eq!(with(5, " \n".into()), None);
    assert!(with(3, "a".repeat(4096 - 16)).is_some());
    assert_eq!(with(3, "a".repeat(4097 - 16)), None);
    let mut blank = turn();
    blank[1].text = " ".into();
    blank[3].text = "\t".into();
    assert_eq!(read(&blank), None);
    let mut unanswered = turn();
    unanswered[5].entry.event = AgentLogEvent::OwnerMessage;
    assert_eq!(read(&unanswered), None);
}

#[test]
fn a_claim_starts_expires_or_interrupts_stored_work() {
    let mut claimed = work();
    assert_eq!(claimed.status, SuggestionStatus::Pending);
    assert!(claimed.id.starts_with("suggestion:") && claimed.id.len() == 11 + 64);
    assert!(claimed.claim(true, 121_000));
    assert_eq!(
        (claimed.status, claimed.started_at_ms, claimed.deadline_ms),
        (SuggestionStatus::Running, Some(121_000), Some(191_000))
    );
    let running = claimed.clone();
    assert!(!claimed.claim(true, 190_999));
    assert_eq!(claimed, running);
    assert!(!claimed.claim(true, 191_000));
    assert_eq!(claimed.status, SuggestionStatus::Failed);
    let observation = claimed.observation.clone().unwrap();
    assert_eq!(observation.elapsed_ms, 70_000);
    assert_eq!(observation.failure, Some(SuggestionFailure::Interrupted));
    let failed = claimed.clone();
    assert!(!claimed.claim(true, 191_000));
    assert_eq!(claimed, failed);

    for (current, now_ms, version) in [
        (false, 1_000, STRATEGY_VERSION),
        (true, 121_001, STRATEGY_VERSION),
        (true, 1_000, "contextual-v2"),
    ] {
        let mut expired = work();
        expired.strategy_version = version.into();
        assert!(!expired.claim(current, now_ms));
        assert_eq!(expired.status, SuggestionStatus::Expired);
        assert_eq!((expired.started_at_ms, expired.deadline_ms), (None, None));
    }
    let mut last = work();
    last.created_at_ms = u64::MAX;
    assert!(last.claim(true, u64::MAX));
    assert_eq!(last.deadline_ms, Some(u64::MAX));
}

#[test]
fn completion_publishes_only_current_ready_suggestions() {
    for (current, status, stored, published) in [
        (true, SuggestionStatus::Ready, SuggestionStatus::Ready, true),
        (
            false,
            SuggestionStatus::Ready,
            SuggestionStatus::Expired,
            false,
        ),
        (
            true,
            SuggestionStatus::Empty,
            SuggestionStatus::Empty,
            false,
        ),
        (
            true,
            SuggestionStatus::Failed,
            SuggestionStatus::Failed,
            false,
        ),
    ] {
        let mut settled = work();
        settled.set = Some(set());
        settled.complete(current, Outcome(status, Some(set())));
        assert_eq!((settled.status, settled.set.is_some()), (stored, published));
        assert_eq!(settled.observation.as_ref().unwrap().elapsed_ms, 5);
        let reading = settled.reading(true);
        assert_eq!((reading.status, reading.set.is_some()), (stored, published));
        let stale = settled.reading(false);
        assert_eq!(stale.status, SuggestionStatus::Expired);
        assert!(stale.set.is_none() && stale.observation.is_some());
    }
    let stored = serde_json::to_value(work()).unwrap();
    assert_eq!(stored["status"], "pending");
    assert_eq!(stored["scope"]["answer_sequence"], 12);
    assert_eq!(
        serde_json::from_value::<SuggestionWork<Scope>>(stored).unwrap(),
        work()
    );
}

#[test]
fn later_work_or_changed_authority_retires_suggestions() {
    let standing = AgentStanding {
        in_sandbox: true,
        ready: true,
        sandbox_accepts_work: true,
        turn_active: false,
        operation: Some(LatestOperation {
            observed: true,
            same_generation: true,
            turn_sequence: 7,
            sequence: 6,
        }),
        queue_delivered: true,
        last_sequence: 15,
    };
    let tail = vec![
        said(14, AgentLogEvent::Other, ""),
        said(15, AgentLogEvent::ToolOutputReported, ""),
    ];
    let owner = SubjectId::new("owner");
    let current = |standing: AgentStanding, tail: &[Said], newer: bool| {
        work().is_current(&agent(), &owner, "authority", standing, tail, newer)
    };
    assert!(current(standing, &tail, false));
    assert!(!current(standing, &tail, true));
    assert!(!current(standing, &tail[..1], false));
    assert!(!work().is_current(&agent(), &owner, "other", standing, &tail, false));
    assert!(!work().is_current(
        &agent(),
        &SubjectId::new("other"),
        "authority",
        standing,
        &tail,
        false
    ));
    assert!(!work().is_current(
        &AgentId("agt_other".into()),
        &owner,
        "authority",
        standing,
        &tail,
        false
    ));
    let without_operation = AgentStanding {
        operation: None,
        ..standing
    };
    assert!(current(without_operation, &tail, false));
    let states: [fn(&mut AgentStanding); 10] = [
        |agent| agent.in_sandbox = false,
        |agent| agent.ready = false,
        |agent| agent.sandbox_accepts_work = false,
        |agent| agent.turn_active = true,
        |agent| agent.queue_delivered = false,
        |agent| agent.last_sequence = 16,
        |agent| agent.operation.as_mut().unwrap().observed = false,
        |agent| agent.operation.as_mut().unwrap().same_generation = false,
        |agent| agent.operation.as_mut().unwrap().turn_sequence = 8,
        |agent| agent.operation.as_mut().unwrap().sequence = 13,
    ];
    for state in states {
        let mut changed = standing;
        state(&mut changed);
        assert!(!current(changed, &tail, false));
    }
    let rows: [fn(&mut Said); 6] = [
        |row| row.entry.event = AgentLogEvent::TurnStarted { turn_sequence: 14 },
        |row| row.entry.event = AgentLogEvent::OwnerMessage,
        |row| row.entry.event = AgentLogEvent::ConversationGap,
        |row| row.opens = true,
        |row| row.entry.sequence = 13,
        |row| row.entry.agent = AgentId("agt_other".into()),
    ];
    for change in rows {
        let mut tail = tail.clone();
        change(&mut tail[0]);
        assert!(!current(standing, &tail, false));
    }
}
