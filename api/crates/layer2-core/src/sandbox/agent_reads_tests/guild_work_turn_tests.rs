//! What a finished turn left for the workspace that gave its work, read
//! from records standing in for the Agent's own.
use super::*;
use crate::guild_shares::work::{
    GuildTokens, GuildTurnAnswer, GuildTurnLeft, GuildTurns, StoredTurns,
};
use crate::guild_shares::GuildShareError;
use crate::sandbox::agent_output_index::{AgentOutputChange, AgentToolOutputState};
use crate::sandbox::store::{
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
    /// Kept in the older form, which is not read here.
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
    /// Every turn a record was opened for, and every place words were
    /// read from.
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
        _: &AgentId,
        _: u64,
        _: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        unreachable!("the conversation was paged")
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
    agent: AgentId,
}

impl Turns {
    async fn new() -> Self {
        let launches = Launches::new().await;
        let record = Arc::new(Record {
            opened: Mutex::new(Opened::Saying(Some(Box::new(finished())))),
            words: Mutex::new(Words::Of(TURN, "All three checks pass.")),
            asked: Mutex::default(),
        });
        Self {
            turns: StoredTurns {
                agents: launches.store.clone(),
                logs: record.clone(),
            },
            record,
            agent: launches.agent.id.clone(),
        }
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
async fn a_record_in_the_older_form_is_not_read_and_one_out_of_reach_is_not_guessed_at() {
    let turns = Turns::new().await;
    let words = Words::Of(TURN, "All three checks pass.");
    // The whole record is in the older form, or only its words are.
    turns.says(Opened::OlderForm, words);
    assert_eq!(turns.left().await, left(GuildTurnAnswer::Unread, None));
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
}
