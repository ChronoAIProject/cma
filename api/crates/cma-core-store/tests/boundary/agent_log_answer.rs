use std::{future::Future, sync::Mutex};

use cma_core_store::agent_log_segments::{
    answer::{read, FinalAnswerRead},
    evidence::EvidenceRecord,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTranscriptRole,
    AgentTurnOutcome,
};
use mongodb::{bson::Document, Client, ClientSession};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Read {
    Source,
    Capture,
    Points(Vec<u64>),
    Evidence(String, String),
}

struct Reader {
    calls: Mutex<Vec<Read>>,
    session: Document,
    content: &'static str,
    terminal_at: &'static str,
    message_sequence: u64,
    message_role: AgentTranscriptRole,
    recorded_turn: u64,
    final_message: bool,
    segmented: bool,
}

impl Reader {
    fn record(&self, call: Read, session: &ClientSession) {
        assert_eq!(session.id(), &self.session);
        self.calls.lock().unwrap().push(call);
    }
}

impl FinalAnswerRead for Reader {
    type Source = Agent;

    fn output_source<'a>(
        &'a self,
        expected: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(Agent, bool), SandboxStoreError>> + Send + 'a {
        self.record(Read::Source, session);
        Box::pin(async move { Ok((expected.clone(), self.segmented)) })
    }

    fn capture<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Self::Source, SandboxStoreError>> + Send + 'a {
        self.record(Read::Capture, session);
        Box::pin(async move { Ok(agent.clone()) })
    }

    fn through(source: &Self::Source) -> u64 {
        source.conversation.last_seq
    }

    fn points<'a>(
        &'a self,
        source: &'a Self::Source,
        sequences: &'a [u64],
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Vec<AgentLogEntry>, SandboxStoreError>> + Send + 'a {
        self.record(Read::Points(sequences.into()), session);
        let row = |seq, kind, appended_at: &str| AgentLogEntry {
            agent_id: source.id.clone(),
            seq,
            kind,
            appended_at: appended_at.into(),
        };
        let output = match sequences {
            [5] => vec![row(
                5,
                AgentLogKind::AgentMessage {
                    content: self.content.into(),
                },
                "2026-09-05T00:00:05Z",
            )],
            [4, 6] => vec![
                row(
                    4,
                    AgentLogKind::TurnStarted {
                        turn_sequence: 4,
                        origin_key: None,
                        model: None,
                    },
                    "2026-09-05T00:00:04Z",
                ),
                row(
                    6,
                    AgentLogKind::TurnCompleted { turn_sequence: 4 },
                    self.terminal_at,
                ),
            ],
            _ => panic!("unexpected points"),
        };
        Box::pin(async move { Ok(output) })
    }

    fn evidence<'a>(
        &'a self,
        _: &'a Self::Source,
        kind: &'a str,
        key: &'a str,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<EvidenceRecord>, SandboxStoreError>> + Send + 'a {
        self.record(Read::Evidence(kind.into(), key.into()), session);
        let record = match (kind, key) {
            ("message", "5") => EvidenceRecord::Message {
                sequence: self.message_sequence,
                turn_sequence: 4,
                role: self.message_role,
            },
            ("turn", "4") => {
                let mut facts = super::super::agent_log_transcript_points::facts();
                facts.turn_sequence = self.recorded_turn;
                facts.first_assistant_sequence = Some(5);
                facts.last_message = Some((5, AgentTranscriptRole::Agent, self.final_message));
                facts.end_sequence = Some(6);
                facts.outcome = AgentTurnOutcome::Completed {
                    at: "2026-09-05T00:00:06Z".into(),
                };
                EvidenceRecord::Turn {
                    facts: Box::new(facts),
                }
            }
            _ => panic!("unexpected indexed record"),
        };
        Box::pin(async move { Ok(Some(record)) })
    }
}

#[tokio::test]
async fn exact_answer_keeps_message_and_terminal_provenance() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    let mut agent = super::super::retained_decisions::agent();
    agent.conversation.last_seq = 7;
    let mut reader = Reader {
        calls: Mutex::default(),
        session: session.id().clone(),
        content: " original answer ",
        terminal_at: "2026-09-05T00:00:06Z",
        message_sequence: 5,
        message_role: AgentTranscriptRole::Agent,
        recorded_turn: 4,
        final_message: true,
        segmented: true,
    };
    let expected = [
        Read::Source,
        Read::Capture,
        Read::Points(vec![5]),
        Read::Evidence("message".into(), "5".into()),
        Read::Evidence("turn".into(), "4".into()),
        Read::Points(vec![4, 6]),
    ];
    let answer = read(&reader, &agent, 5, &mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.turn_sequence, 4);
    assert_eq!(answer.message.sequence, 5);
    assert_eq!(answer.message.role, AgentTranscriptRole::Agent);
    assert_eq!(answer.message.content, " original answer ");
    assert_eq!(answer.message.appended_at, "2026-09-05T00:00:05Z");
    assert_eq!(std::mem::take(reader.calls.get_mut().unwrap()), expected);

    for sequence in [0, 8] {
        assert!(matches!(
            read(&reader, &agent, sequence, &mut session).await,
            Err(SandboxStoreError::NotFound)
        ));
        assert_eq!(
            std::mem::take(reader.calls.get_mut().unwrap()),
            [Read::Source, Read::Capture]
        );
    }
    let corruption = SandboxStoreError::Corrupt(
        "final answer evidence does not match its certified source".into(),
    );
    reader.message_sequence = 6;
    assert_eq!(
        read(&reader, &agent, 5, &mut session).await.err().unwrap(),
        corruption
    );
    assert_eq!(
        std::mem::take(reader.calls.get_mut().unwrap()),
        expected[..4]
    );
    reader.message_sequence = 5;
    // The same two numbers recorded for an Owner message never become an answer.
    reader.message_role = AgentTranscriptRole::Owner;
    assert_eq!(
        read(&reader, &agent, 5, &mut session).await.err().unwrap(),
        corruption
    );
    assert_eq!(
        std::mem::take(reader.calls.get_mut().unwrap()),
        expected[..4]
    );
    reader.message_role = AgentTranscriptRole::Agent;
    reader.recorded_turn = 3;
    reader.final_message = false;
    assert!(matches!(
        read(&reader, &agent, 5, &mut session).await,
        Err(error) if error == corruption
    ));
    assert_eq!(
        std::mem::take(reader.calls.get_mut().unwrap()),
        expected[..5]
    );
    reader.recorded_turn = 4;
    assert!(matches!(
        read(&reader, &agent, 5, &mut session).await,
        Err(SandboxStoreError::NotFound)
    ));
    assert_eq!(
        std::mem::take(reader.calls.get_mut().unwrap()),
        expected[..5]
    );
    reader.final_message = true;
    reader.terminal_at = "2026-09-05T00:00:09Z";
    assert_eq!(
        read(&reader, &agent, 5, &mut session).await.err().unwrap(),
        corruption
    );
    assert_eq!(std::mem::take(reader.calls.get_mut().unwrap()), expected);
    reader.terminal_at = "2026-09-05T00:00:06Z";
    reader.content = "\u{2003}\t";
    assert_eq!(
        read(&reader, &agent, 5, &mut session).await.err().unwrap(),
        corruption
    );
    assert_eq!(std::mem::take(reader.calls.get_mut().unwrap()), expected);
    reader.segmented = false;
    assert!(read(&reader, &agent, 5, &mut session)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        std::mem::take(reader.calls.get_mut().unwrap()),
        [Read::Source]
    );
}
