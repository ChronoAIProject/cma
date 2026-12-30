//! What a finished turn left for the workspace that gave its work, read
//! from records standing in for the Agent's own.
use super::*;
use crate::guild_shares::work::{
    GuildTokens, GuildTurnAnswer, GuildTurnLeft, GuildTurns, StoredTurns,
};
use crate::guild_shares::GuildShareError;
use layer2_core::sandbox::agent_output_index::{AgentOutputChange, AgentToolOutputState};
use layer2_core::sandbox::store::{
    breaks_answer_turn,
    indexed::{AgentOutputMetadata, AgentOutputReader, AgentOutputTurn},
    AgentLogFinalAnswer, AgentLogStore, AgentResponseLogStore, AgentResponseLogWindow,
};
use std::sync::Mutex;

const TURN: u64 = 7;
/// Where the turn's last words stand in the record.
const LAST: u64 = 12;

/// How opening the record of a turn goes.
#[derive(Clone)]
enum Opened {
    /// Kept in the older form, with no index of its turns: its rows are
    /// read.
    OlderForm,
    /// Open, and saying this of the turn asked for.
    Saying(Option<Box<AgentLogTurnFacts>>),
    NotFound,
    Corrupt,
    OutOfReach,
}

/// How reading the turn's last words goes.
#[derive(Clone, Copy)]
enum Words {
    /// These, of this turn.
    Of(u64, &'static str),
    OlderForm,
    NotAnAnswer,
    OutOfReach,
}

struct Record {
    opened: Mutex<Opened>,
    words: Mutex<Words>,
    /// The rows of a record in the older form, its first row first.
    /// `None` while they are out of reach.
    rows: Mutex<Option<Vec<AgentLogKind>>>,
    /// Every turn a record was opened for, every place words were read
    /// from, and every row after which rows were read.
    asked: Mutex<Vec<(&'static str, Option<u64>)>>,
}

struct Reader(AgentOutputMetadata);

/// Nothing of the conversation is read but what the record says of the
/// turn: no page of it is asked for.
#[async_trait]
impl AgentOutputReader for Reader {
    fn metadata(&self) -> &AgentOutputMetadata {
        &self.0
    }
    async fn changes(
        &mut self,
        _: u64,
        _: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        unreachable!("the turn's output was paged")
    }
    async fn tool(&mut self, _: &str) -> Result<AgentToolOutputState, SandboxStoreError> {
        unreachable!("a tool's output was read")
    }
    async fn points(&mut self, _: &[u64]) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        unreachable!("entries of the conversation were read")
    }
    async fn source_page(
        &mut self,
        _: u64,
        _: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        unreachable!("the conversation was paged")
    }
}

#[async_trait]
impl AgentResponseLogStore for Record {
    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        self.asked.lock().unwrap().push(("opened", turn));
        let facts = match self.opened.lock().unwrap().clone() {
            Opened::OlderForm => return Ok(None),
            Opened::Saying(facts) => facts.map(|facts| *facts),
            Opened::NotFound => return Err(SandboxStoreError::NotFound),
            Opened::Corrupt => return Err(SandboxStoreError::Corrupt("unreadable".into())),
            Opened::OutOfReach => return Err(SandboxStoreError::Unavailable("down".into())),
        };
        let metadata = AgentOutputMetadata {
            agent_id: agent.id.clone(),
            through: 20,
            created_at: GRANTED.into(),
            runtime_generation: Some(1),
            active_turn: None,
            initial_model: None,
            turn: facts.map(|facts| AgentOutputTurn {
                facts,
                legacy_model_known: false,
                usage_sequence: None,
                terminal_sequence: None,
                prewrite_sequence: None,
            }),
            index: None,
        };
        Ok(Some(Box::new(Reader(metadata))))
    }

    async fn agent_response_log_window(
        &self,
        _: &Agent,
        _: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        unreachable!("the older form of the record was read")
    }
}

#[async_trait]
impl AgentLogStore for Record {
    async fn append_agent_log(
        &self,
        _: &AgentId,
        _: String,
        _: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        unreachable!("reading what a turn left wrote to its record")
    }
    async fn agent_log(
        &self,
        id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.asked.lock().unwrap().push(("rows", Some(after)));
        let rows = self.rows.lock().unwrap();
        let rows = rows
            .as_ref()
            .ok_or_else(|| SandboxStoreError::Unavailable("down".into()))?;
        let from = usize::try_from(after).unwrap().min(rows.len());
        let page = rows[from..]
            .iter()
            .take(usize::from(limit))
            .zip(after + 1..);
        let page = page.map(|(kind, seq)| AgentLogEntry {
            agent_id: id.clone(),
            seq,
            appended_at: SOON.into(),
            kind: kind.clone(),
        });
        Ok(page.collect())
    }
    async fn agent_log_final_answer(
        &self,
        _: &Agent,
        sequence: u64,
    ) -> Result<Option<AgentLogFinalAnswer>, SandboxStoreError> {
        self.asked.lock().unwrap().push(("words", Some(sequence)));
        match *self.words.lock().unwrap() {
            Words::Of(turn_sequence, content) => Ok(Some(AgentLogFinalAnswer {
                turn_sequence,
                message: AgentTranscriptMessage {
                    sequence,
                    role: AgentTranscriptRole::Agent,
                    content: content.into(),
                    appended_at: SOON.into(),
                },
            })),
            Words::OlderForm => Ok(None),
            Words::NotAnAnswer => Err(SandboxStoreError::NotFound),
            Words::OutOfReach => Err(SandboxStoreError::Unavailable("down".into())),
        }
    }
}

/// What the record says of a turn that finished by itself with an answer
/// and a count of what it used.
fn finished() -> AgentLogTurnFacts {
    AgentLogTurnFacts {
        turn_sequence: TURN,
        previous_turn: None,
        started_at: GRANTED.into(),
        origin_key: None,
        model: None,
        legacy_model_known: false,
        response_usage: Some(AgentTurnUsage {
            turn_sequence: TURN,
            input_tokens: 1_200,
            output_tokens: 340,
        }),
        response_usage_sequence: Some(LAST + 1),
        prewrite_failure_sequence: None,
        approval_change_sequence: None,
        conversation_id: "conversation-1".into(),
        runtime_generation: 1,
        usage: None,
        usage_sequence: None,
        owner_sequence: Some(TURN + 1),
        first_assistant_sequence: Some(LAST),
        last_message: Some((LAST, AgentTranscriptRole::Agent, true)),
        metadata_sequence: None,
        lost_frames: 0,
        first_gap_sequence: None,
        end_sequence: Some(LAST + 2),
        source_completed: true,
        title_eligible: false,
        outcome: AgentTurnOutcome::Completed { at: SOON.into() },
    }
}

struct Turns {
    record: Arc<Record>,
    turns: StoredTurns<InMemorySandboxStore, Record>,
    store: Arc<InMemorySandboxStore>,
    agent: AgentId,
}

impl Turns {
    async fn new() -> Self {
        let launches = Launches::new().await;
        let record = Arc::new(Record {
            opened: Mutex::new(Opened::Saying(Some(Box::new(finished())))),
            words: Mutex::new(Words::Of(TURN, "All three checks pass.")),
            rows: Mutex::new(Some(Vec::new())),
            asked: Mutex::default(),
        });
        Self {
            turns: StoredTurns {
                agents: launches.store.clone(),
                logs: record.clone(),
            },
            record,
            store: launches.store.clone(),
            agent: launches.agent.id.clone(),
        }
    }

    /// The record is in the older form and holds `rows`, and the Agent
    /// counts `counted` rows as written.
    async fn keeps(&self, rows: Vec<AgentLogKind>, counted: usize) {
        let mut agent = self.store.get_agent(&self.agent).await.unwrap().unwrap();
        let revision = agent.revision;
        agent.revision += 1;
        agent.conversation.last_seq = counted as u64;
        self.store.save_agent(revision, agent).await.unwrap();
        *self.record.opened.lock().unwrap() = Opened::OlderForm;
        *self.record.rows.lock().unwrap() = Some(rows);
        self.record.asked.lock().unwrap().clear();
    }

    /// What the turn left in a record of `rows` that are all counted.
    async fn left_of(&self, rows: Vec<AgentLogKind>) -> Result<GuildTurnLeft, GuildShareError> {
        let counted = rows.len();
        self.keeps(rows, counted).await;
        self.left().await
    }

    fn says(&self, opened: Opened, words: Words) {
        *self.record.opened.lock().unwrap() = opened;
        *self.record.words.lock().unwrap() = words;
    }

    async fn left(&self) -> Result<GuildTurnLeft, GuildShareError> {
        self.turns.left(&self.agent, TURN).await
    }
}

const USED: Option<GuildTokens> = Some(GuildTokens {
    input: 1_200,
    output: 340,
});

fn left(
    answer: GuildTurnAnswer,
    tokens: Option<GuildTokens>,
) -> Result<GuildTurnLeft, GuildShareError> {
    Ok(GuildTurnLeft { answer, tokens })
}

#[tokio::test]
async fn a_turn_that_finished_by_itself_leaves_its_last_words_and_what_it_used() {
    let turns = Turns::new().await;
    let whole = GuildTurnAnswer::Whole("All three checks pass.".into());
    assert_eq!(turns.left().await, left(whole, USED));
    // The record was opened for that turn, and its words were read from
    // where the record says the turn's last ones stand.
    let asked = turns.record.asked.lock().unwrap().clone();
    assert_eq!(asked, [("opened", Some(TURN)), ("words", Some(LAST))]);

    // What it used is not said yet: the answer is there all the same.
    let mut uncounted = finished();
    uncounted.response_usage = None;
    uncounted.response_usage_sequence = None;
    turns.says(
        Opened::Saying(Some(Box::new(uncounted))),
        Words::Of(TURN, "Done."),
    );
    assert_eq!(
        turns.left().await,
        left(GuildTurnAnswer::Whole("Done.".into()), None)
    );

    // An answer is not shown where what a turn left is printed.
    let shown = format!("{:?}", turns.left().await.unwrap());
    assert!(
        shown.contains("Whole") && !shown.contains("Done"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_turn_without_last_words_that_can_be_read_whole_leaves_none() {
    let turns = Turns::new().await;
    let broken = || left(GuildTurnAnswer::Broken, USED);
    let words = Words::Of(TURN, "Half of an");
    // It failed, or was stopped.
    for outcome in [
        AgentTurnOutcome::Interrupted { at: SOON.into() },
        AgentTurnOutcome::Active,
    ] {
        let mut facts = finished();
        facts.outcome = outcome;
        turns.says(Opened::Saying(Some(Box::new(facts))), words);
        assert_eq!(turns.left().await, broken());
    }
    // Part of what it said was lost on the way into the record.
    let mut facts = finished();
    facts.lost_frames = 1;
    turns.says(Opened::Saying(Some(Box::new(facts))), words);
    assert_eq!(turns.left().await, broken());
    // Its last words were the owner's, or it ended on none.
    for last in [
        Some((LAST, AgentTranscriptRole::Owner, true)),
        Some((LAST, AgentTranscriptRole::Agent, false)),
        None,
    ] {
        let mut facts = finished();
        facts.last_message = last;
        turns.says(Opened::Saying(Some(Box::new(facts))), words);
        assert_eq!(turns.left().await, broken());
    }
    // None of those read any words.
    let asked = turns.record.asked.lock().unwrap().clone();
    assert!(asked.iter().all(|(what, _)| *what == "opened"));

    // The words found there are another turn's, or no answer.
    turns.says(
        Opened::Saying(Some(Box::new(finished()))),
        Words::Of(TURN + 20, "Later."),
    );
    assert_eq!(turns.left().await, broken());
    turns.says(
        Opened::Saying(Some(Box::new(finished()))),
        Words::NotAnAnswer,
    );
    assert_eq!(turns.left().await, broken());

    // The record says nothing of the turn, speaks of another, or cannot
    // be read as a record at all. Then nothing is known of what it used.
    let nothing = || left(GuildTurnAnswer::Broken, None);
    let mut other = finished();
    other.turn_sequence = TURN + 20;
    for opened in [
        Opened::Saying(None),
        Opened::Saying(Some(Box::new(other))),
        Opened::NotFound,
        Opened::Corrupt,
    ] {
        turns.says(opened, words);
        assert_eq!(turns.left().await, nothing());
    }
    // Nothing is left of an Agent that is gone.
    let gone = turns.turns.left(&AgentId("agt_gone".into()), TURN).await;
    assert_eq!(gone, nothing());
}

#[tokio::test]
async fn words_a_record_cannot_place_are_not_read_and_one_out_of_reach_is_not_guessed_at() {
    let turns = Turns::new().await;
    let words = Words::Of(TURN, "All three checks pass.");
    // The record says which turn it was, and cannot say where its words
    // stand.
    turns.says(Opened::Saying(Some(Box::new(finished()))), Words::OlderForm);
    assert_eq!(turns.left().await, left(GuildTurnAnswer::Unread, USED));

    // Out of reach now is not the same as nothing there.
    turns.says(Opened::OutOfReach, words);
    assert_eq!(turns.left().await, Err(GuildShareError::Unavailable));
    turns.says(
        Opened::Saying(Some(Box::new(finished()))),
        Words::OutOfReach,
    );
    assert_eq!(turns.left().await, Err(GuildShareError::Unavailable));

    // Neither are the rows of a record in the older form.
    turns.keeps(Vec::new(), 16).await;
    *turns.record.rows.lock().unwrap() = None;
    assert_eq!(turns.left().await, Err(GuildShareError::Unavailable));
}

fn started(turn_sequence: u64) -> AgentLogKind {
    AgentLogKind::TurnStarted {
        turn_sequence,
        model: None,
        origin_key: None,
    }
}

fn owner(content: &str) -> AgentLogKind {
    let content = content.into();
    AgentLogKind::OwnerMessage { content }
}

fn agent(content: &str) -> AgentLogKind {
    let content = content.into();
    AgentLogKind::AgentMessage { content }
}

/// The count of what `turn` used so far.
fn used(turn: u64, input: u64, output: u64) -> AgentLogKind {
    AgentLogKind::UsageUpdated {
        input_tokens: 9_000,
        output_tokens: 900,
        context_used: 9_900,
        context_window: None,
        turn_sequence: Some(turn),
        turn_input_tokens: input,
        turn_output_tokens: output,
    }
}

fn completed(turn_sequence: u64) -> AgentLogKind {
    AgentLogKind::TurnCompleted { turn_sequence }
}

/// A record in the older form: an earlier turn in its first six rows,
/// the turn asked about from row `TURN` with `said` after its first row,
/// and a later turn after that.
fn record(said: Vec<AgentLogKind>) -> Vec<AgentLogKind> {
    let mode = "plan".to_owned();
    let mut rows = vec![
        started(1),
        owner("An earlier question."),
        agent("An earlier answer."),
        used(1, 77, 7),
        completed(1),
        AgentLogKind::ModeChanged { mode },
        started(TURN),
    ];
    rows.extend(said);
    let next = rows.len() as u64 + 1;
    rows.extend([
        started(next),
        owner("A later question."),
        agent("A later answer."),
        used(next, 55, 5),
        completed(next),
    ]);
    rows
}

/// What a turn that finished by itself wrote after its first row.
fn said() -> Vec<AgentLogKind> {
    vec![
        owner("Does the build pass?"),
        agent("Looking at the checks."),
        used(TURN, 100, 20),
        agent("All three checks pass."),
        completed(TURN),
        used(TURN, 1_200, 340),
    ]
}

#[tokio::test]
async fn a_turn_in_a_record_of_the_older_form_leaves_the_same_read_from_its_own_rows() {
    let turns = Turns::new().await;
    let whole = || GuildTurnAnswer::Whole("All three checks pass.".into());
    assert_eq!(turns.left_of(record(said())).await, left(whole(), USED));
    // The turn's first row was read, and then the rows after it. No row
    // before the turn was.
    let asked = turns.record.asked.lock().unwrap().clone();
    let rows = [("rows", Some(TURN - 1)), ("rows", Some(TURN))];
    assert_eq!(asked[0], ("opened", Some(TURN)));
    assert_eq!(asked[1..], rows);

    // What it used may be counted the older way, and after its end. A
    // count of another turn's is not this one's.
    let mut counted = said();
    counted.pop();
    counted.push(AgentLogKind::Usage {
        input_tokens: 800,
        output_tokens: 80,
        context_used: 880,
        context_window: None,
    });
    counted.push(used(1, 5, 5));
    let counted_as = Some(GuildTokens {
        input: 800,
        output: 80,
    });
    let expected = left(whole(), counted_as);
    assert_eq!(turns.left_of(record(counted)).await, expected);
    // Not counted yet: the answer is there all the same.
    let uncounted = vec![owner("Well?"), agent("Done."), completed(TURN)];
    let done = GuildTurnAnswer::Whole("Done.".into());
    assert_eq!(turns.left_of(record(uncounted)).await, left(done, None));
    // The turn is the last thing in the record.
    let mut rows = record(said());
    rows.truncate(TURN as usize + said().len());
    assert_eq!(turns.left_of(rows).await, left(whole(), USED));
}

#[tokio::test]
async fn a_turn_whose_own_rows_do_not_end_in_an_answer_leaves_none_in_the_older_form() {
    let turns = Turns::new().await;
    let broken = |counted| left(GuildTurnAnswer::Broken, counted);
    let counted = Some(GuildTokens {
        input: 100,
        output: 20,
    });
    let class = "runtime_lost".to_owned();
    let failure = TypedFailure {
        class,
        detail: "The runtime went away.".into(),
    };
    let ends = [
        // It failed, was stopped, or ended under another turn's name.
        AgentLogKind::TurnFailed {
            turn_sequence: TURN,
            failure,
        },
        AgentLogKind::TurnInterrupted {
            turn_sequence: TURN,
        },
        completed(1),
        // Part of what it put out was lost.
        AgentLogKind::ConversationGap { frames: 2 },
        // Its last words were the owner's, or it ended on none.
        owner("Stop there."),
        agent("  "),
    ];
    for row in ends {
        // Each stands where the turn's end stood, or just before it.
        let mut rows = said();
        rows.pop();
        if breaks_answer_turn(&row) && !matches!(row, AgentLogKind::ConversationGap { .. }) {
            rows.pop();
        }
        let end = rows.len().min(4);
        rows.insert(end, row);
        assert_eq!(turns.left_of(record(rows)).await, broken(counted));
    }
    // The next turn began before it ended, or the record ends before
    // it does.
    let mut unended = said();
    unended.truncate(4);
    assert_eq!(
        turns.left_of(record(unended.clone())).await,
        broken(counted)
    );
    let mut rows = record(unended);
    rows.truncate(TURN as usize + 4);
    assert_eq!(turns.left_of(rows).await, broken(counted));

    // The row named is not the first of a turn, or of this turn, or the
    // record holds fewer rows than are counted.
    let mut rows = record(said());
    rows[TURN as usize - 1] = owner("Not a turn.");
    assert_eq!(turns.left_of(rows).await, broken(None));
    let mut rows = record(said());
    rows[TURN as usize - 1] = started(TURN + 1);
    assert_eq!(turns.left_of(rows).await, broken(None));
    let rows = record(said());
    let counted = rows.len() + 3;
    turns.keeps(rows, counted).await;
    assert_eq!(turns.left().await, broken(None));
    turns.keeps(record(said()), TURN as usize - 1).await;
    assert_eq!(turns.left().await, broken(None));
}

#[tokio::test]
async fn a_turn_too_long_to_read_through_in_the_older_form_is_not_told() {
    let turns = Turns::new().await;
    let unread = || left(GuildTurnAnswer::Unread, None);
    let step = || AgentLogKind::ModeChanged {
        mode: "plan".into(),
    };
    // Its end stands past the last row that is read: 2,048 rows, the
    // turn's first among them.
    let mut long = vec![owner("Go on."), used(TURN, 100, 20)];
    long.extend(std::iter::repeat_with(step).take(2_044));
    long.extend([agent("All three checks pass."), completed(TURN)]);
    assert_eq!(turns.left_of(record(long.clone())).await, unread());
    let asked = turns.record.asked.lock().unwrap().clone();
    let last = asked.iter().filter_map(|(_, after)| *after).max();
    assert!(last < Some(TURN + 2_047), "{asked:?}");
    // One row fewer, and its end is the last row read.
    long.remove(2);
    let whole = GuildTurnAnswer::Whole("All three checks pass.".into());
    let counted = Some(GuildTokens {
        input: 100,
        output: 20,
    });
    assert_eq!(turns.left_of(record(long)).await, left(whole, counted));

    // Its rows weigh more than is read.
    let heavy = "x".repeat(1024 * 1024);
    let mut rows = vec![owner("Go on.")];
    rows.extend(std::iter::repeat_with(|| agent(&heavy)).take(4));
    rows.extend([agent("All three checks pass."), completed(TURN)]);
    assert_eq!(turns.left_of(record(rows)).await, unread());

    // A turn that ended within what is read is told, with what it was
    // seen to use by then.
    let mut rows = said();
    rows.pop();
    rows.extend(std::iter::repeat_with(step).take(2_100));
    rows.push(used(TURN, 1_200, 340));
    let whole = GuildTurnAnswer::Whole("All three checks pass.".into());
    assert_eq!(turns.left_of(record(rows)).await, left(whole, counted));
}

#[tokio::test]
async fn guild_question_requires_the_live_conversation_without_reading_private_rows() {
    use crate::guild_shares::work::GuildQuestionCaller;
    let t = Turns::new().await;
    let mut agent = t.store.get_agent(&t.agent).await.unwrap().unwrap();
    let revision = agent.revision;
    let mut caller = GuildQuestionCaller {
        agent_id: agent.id.clone(),
        owner: agent.owner.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        conversation: "original".into(),
    };
    assert_eq!(t.turns.active(&caller).await.unwrap(), None);
    agent.conversation.conversation_id = Some(caller.conversation.clone());
    agent.conversation.active_turn = Some(TURN);
    agent.conversation.last_seq = TURN;
    agent.revision += 1;
    t.store.save_agent(revision, agent).await.unwrap();
    assert_eq!(t.turns.active(&caller).await.unwrap(), Some(TURN));
    caller.conversation = "elsewhere".into();
    assert_eq!(t.turns.active(&caller).await.unwrap(), None);
    assert!(t.record.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn guild_question_needs_the_original_live_grant_and_mapping() {
    let l = Launches::granted().await;
    let service = l.serving();
    let command = l.queued().await;
    let record = GuildLaunchUse::admitted(
        GuildLaunchUseId::generate(),
        &l.grant,
        "run-one",
        command.receipt.envelope.command_id.clone(),
        command.receipt.response_id.clone().unwrap(),
        GRANTED,
    );
    assert!(service.question_granted(&record, WORKSPACE).await.unwrap());
    assert!(!service
        .question_granted(&record, "elsewhere")
        .await
        .unwrap());
    l.grants.set_now(EXPIRES);
    assert!(!service.question_granted(&record, WORKSPACE).await.unwrap());
    l.grants.set_now(SOON);
    l.share_moved_on(GuildShareState::Active).await;
    assert!(!service.question_granted(&record, WORKSPACE).await.unwrap());
}
