use std::{future::Future, pin::Pin};

use super::{
    agent_log_conversation::in_segments,
    agent_log_legacy_proof::{agent_at, integrity, row, steps, FixtureReads, LentStore},
    played_server::{page, DATABASE},
    title_claims::first_turn,
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::log_store::AgentLogs,
    agent_log_storage::metadata::hash_raw,
    agent_title_state::mutation::rules::Source,
    agent_titles::{map_store_error, rules::*, snapshot_session, TitleReadPort},
    CoreStore,
};
use layer2_core::{
    ids::WorkspaceId,
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTitleStoreError,
        SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus,
    },
};
use mongodb::bson::{Document, RawDocumentBuf};

const LINEAGE: TitleLineage<'static> = TitleLineage {
    workspace: "wks",
    worktree: "tree",
};

#[test]
fn a_page_reads_one_extra_row_within_its_limits() {
    assert_eq!(title_page_lookahead(1, 200, None), Some(2));
    assert_eq!(title_page_lookahead(200, 200, Some("agt")), Some(201));
    assert_eq!(title_page_lookahead(0, 200, None), None);
    assert_eq!(title_page_lookahead(201, 200, None), None);
    assert_eq!(title_page_lookahead(10, 200, Some("")), None);
}

#[test]
fn an_unknown_attempt_blocks_only_a_replacement() {
    let fallback = |attempt, retry_due| TitleCandidate {
        attempt,
        retry_due,
        stored: Some(Source::Fallback),
    };
    for known in [
        TitleAttempt::Legacy,
        TitleAttempt::Ready,
        TitleAttempt::Retained(Some("title")),
    ] {
        assert!(title_candidate_needed(fallback(known, true)));
    }
    for unknown in [TitleAttempt::LegacyUnknown, TitleAttempt::Retained(None)] {
        assert!(!title_candidate_needed(fallback(unknown, true)));
        let untitled = TitleCandidate {
            stored: None,
            ..fallback(unknown, true)
        };
        assert!(title_candidate_needed(untitled));
    }
    let accepted = fallback(TitleAttempt::Retained(Some("title")), false);
    assert!(title_candidate_needed(accepted));
    assert!(!title_candidate_needed(fallback(
        TitleAttempt::Ready,
        false
    )));
    for settled in [Source::Generated, Source::User] {
        assert!(!title_candidate_needed(TitleCandidate {
            stored: Some(settled),
            retry_due: true,
            ..accepted
        }));
    }
}

#[test]
fn a_segmented_log_never_uses_the_complete_reader() {
    assert_eq!(title_source(true), TitleSource::Indexed);
    assert_eq!(title_source(false), TitleSource::PrefixThenComplete);
}

#[test]
fn a_row_belongs_to_the_agent_and_its_creation() {
    let other_workspace = TitleLineage {
        workspace: "other",
        ..LINEAGE
    };
    let other_worktree = TitleLineage {
        worktree: "other",
        ..LINEAGE
    };
    let row =
        |agent, sequence, read, created| title_row("agt", agent, sequence, read, created, LINEAGE);
    // A prefix counts its rows. A complete scan leaves the sequence to its own reader.
    for read in [Some(0), None] {
        assert_eq!(row("agt", 1, read, Some(LINEAGE)), TitleRow::Keep);
        for foreign in [other_workspace, other_worktree] {
            assert_eq!(row("agt", 1, read, Some(foreign)), TitleRow::ForeignLineage);
        }
        assert_eq!(
            row("other", 1, read, Some(LINEAGE)),
            TitleRow::OutOfSequence
        );
    }
    assert_eq!(row("agt", 2, Some(1), None), TitleRow::Keep);
    assert_eq!(row("agt", 9, None, None), TitleRow::Keep);
    assert_eq!(row("agt", 1, None, None), TitleRow::Keep);
    assert_eq!(row("agt", 1, Some(0), None), TitleRow::ForeignLineage);
    for read in [Some(1), None] {
        assert_eq!(row("agt", 2, read, Some(LINEAGE)), TitleRow::ForeignLineage);
    }
    for (sequence, read) in [(0, 0), (3, 1), (1, 1), (0, u64::MAX)] {
        assert_eq!(
            row("agt", sequence, Some(read), Some(LINEAGE)),
            TitleRow::OutOfSequence
        );
    }
}

#[test]
fn a_prefix_read_needs_both_switches_and_a_longer_log() {
    assert!(title_prefix_allowed(true, || true, 201, 200));
    assert!(!title_prefix_allowed(true, || true, 200, 200));
    assert!(!title_prefix_allowed(true, || false, 201, 200));
    // The Agent selection is not asked while the bounded reader is off.
    assert!(!title_prefix_allowed(
        false,
        || panic!("selection was read"),
        201,
        200
    ));
}

#[test]
fn a_changed_agent_refuses_before_the_integrity_proof() {
    let read = |stored, proof| title_read(&7, &stored, proof, |left, right| left == right);
    assert_eq!(read(7, Some(true)), TitleRead::Read);
    assert_eq!(read(7, None), TitleRead::Read);
    assert_eq!(read(7, Some(false)), TitleRead::ReadComplete);
    for proof in [Some(false), Some(true), None] {
        assert_eq!(read(8, proof), TitleRead::Changed);
    }
}

#[test]
fn a_prefix_counts_every_row_byte() {
    assert_eq!(title_prefix_bytes(10, 10, 20), Some(20));
    assert_eq!(title_prefix_bytes(10, 11, 20), None);
    assert_eq!(title_prefix_bytes(usize::MAX, 1, usize::MAX), None);
}

#[test]
fn only_a_full_prefix_is_certified() {
    assert!(title_prefix_complete(200, 200));
    assert!(!title_prefix_complete(199, 200));
    assert!(!title_prefix_complete(201, 200));
}

/// An error without a sample does not compile, because the match names every error.
macro_rules! store_errors {
    ($($kind:ident $(($value:expr))? $({ $($field:ident: $part:expr),* })?,)*) => {
        fn every_store_error() -> Vec<(&'static str, SandboxStoreError)> {
            vec![$((stringify!($kind), SandboxStoreError::$kind $(($value))? $({ $($field: $part),* })?)),*]
        }

        fn error_name(error: &SandboxStoreError) -> &'static str {
            match error {
                $(SandboxStoreError::$kind { .. } => stringify!($kind),)*
            }
        }
    };
}

store_errors! {
    AccountDeletionInProgress,
    CreditRestricted,
    Budget(layer2_core::budget::BudgetError::Unavailable),
    AdmissionPaused,
    SessionCapacityUnavailable,
    TransactionCleanupCapacityExhausted,
    NotFound,
    Duplicate,
    Conflict,
    AuthorityEnded,
    CheckpointInProgress,
    LifecycleBusy { status: SandboxStatus::Paused, reason: SandboxLifecycleBlocker::NotActive },
    SequenceConflict,
    CaptureAdvanced,
    CommandOutputMismatch,
    AgentLogCapacityExceeded,
    LimitReached { limit: 1, live: 1, usage: SandboxQuotaUsage::default() },
    GlobalCapacityReached,
    SandboxNotReady,
    RetainedRuntimeUnverified,
    WorkspaceRemovalSandboxPaused,
    WorkspaceNameConflict,
    WorkspaceLimitReached { limit: 1, live: 1 },
    WorkspaceHasLiveAgents,
    WorkspaceOriginConflict,
    WorkspaceRecoveryConflict,
    SandboxOriginConflict,
    WorkspaceNotReady,
    AgentLimitReached { limit: 1, live: 1 },
    FirstMessageAttributionInvalid,
    AgentCreationConflict,
    InvalidPage,
    InvalidTransaction("private detail"),
    Unavailable("private detail".into()),
    AgentMessageUpdateUnpublished("private detail".into()),
    Corrupt("private detail".into()),
}

#[test]
fn store_failures_keep_their_title_meaning() {
    // Six errors have distinct title outcomes. Credit restriction uses the usual unavailable outcome.
    let named = [
        (
            "NotFound",
            StoreFailure::NotFound,
            AgentTitleStoreError::NotFound,
        ),
        (
            "Duplicate",
            StoreFailure::Duplicate,
            AgentTitleStoreError::Duplicate,
        ),
        (
            "SequenceConflict",
            StoreFailure::SequenceConflict,
            AgentTitleStoreError::SequenceConflict,
        ),
        (
            "AgentLogCapacityExceeded",
            StoreFailure::LogCapacity,
            AgentTitleStoreError::AgentLogCapacityExceeded,
        ),
        (
            "InvalidPage",
            StoreFailure::InvalidPage,
            AgentTitleStoreError::InvalidPage,
        ),
        (
            "Corrupt",
            StoreFailure::Corrupt,
            AgentTitleStoreError::Corrupt,
        ),
        (
            "CreditRestricted",
            StoreFailure::Other,
            AgentTitleStoreError::Unavailable,
        ),
    ];
    let errors = every_store_error();
    assert_eq!(errors.len(), 36);
    for (name, error) in errors {
        assert_eq!(error_name(&error), name);
        let (failure, title) = named.iter().find(|(known, ..)| *known == name).map_or(
            (StoreFailure::Other, AgentTitleStoreError::Unavailable),
            |(_, failure, title)| (*failure, title.clone()),
        );
        assert_eq!(StoreFailure::from(error.clone()), failure, "{name}");
        assert_eq!(map_store_error(error), title, "{name}");
    }
    // Each title failure has its own public error.
    for (failure, title) in [
        (TitleFailure::NotFound, AgentTitleStoreError::NotFound),
        (TitleFailure::Duplicate, AgentTitleStoreError::Duplicate),
        (
            TitleFailure::SequenceConflict,
            AgentTitleStoreError::SequenceConflict,
        ),
        (
            TitleFailure::LogCapacity,
            AgentTitleStoreError::AgentLogCapacityExceeded,
        ),
        (TitleFailure::InvalidPage, AgentTitleStoreError::InvalidPage),
        (TitleFailure::Corrupt, AgentTitleStoreError::Corrupt),
        (TitleFailure::Unavailable, AgentTitleStoreError::Unavailable),
    ] {
        assert_eq!(AgentTitleStoreError::from(failure), title);
    }
}

#[test]
fn a_stored_title_is_read_from_its_own_columns() {
    use cma_core_store::agent_title_state::read_title_state;
    use layer2_core::sandbox::AgentTitleSource;
    use mongodb::bson::{doc, Bson};

    let mut agent = super::retained_decisions::agent();
    let stored = |row, agent: &_| read_title_state(&row, agent).map(|state| state.stored);
    assert_eq!(stored(doc! {}, &agent).unwrap(), None);
    agent.title = Some("Kept title".into());

    // An old row names neither the source nor the time of its title.
    let legacy = stored(doc! {}, &agent).unwrap().unwrap();
    assert_eq!(legacy.agent_id, agent.id);
    assert_eq!(legacy.title.as_str(), "Kept title");
    assert_eq!(legacy.source, AgentTitleSource::User);
    assert_eq!(legacy.set_at, agent.created_at);

    let row = doc! {"title": "Kept title", "title_source": "user", "title_set_at": "2026-09-05T00:00:09Z"};
    let current = stored(row, &agent).unwrap().unwrap();
    assert_eq!(current.set_at, "2026-09-05T00:00:09Z");

    for refused in [
        doc! {"title": "Other title"},
        doc! {"title": Bson::Null},
        doc! {"title_source": "generated"},
        doc! {"title_source": "unknown"},
        doc! {"title_set_at": "not a time"},
    ] {
        assert!(matches!(
            stored(refused, &agent),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
}

#[tokio::test]
async fn a_snapshot_session_keeps_the_exact_read_time() {
    // Opening a session needs no server.
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let time = mongodb::bson::Timestamp {
        time: 1_767_139_200,
        increment: 7,
    };
    for expected in [Some(time), None] {
        let session = snapshot_session(&client, expected).await.unwrap();
        assert_eq!(session.snapshot_time(), expected);
    }
}

/// The title readers over the lent logs of a played store.
struct Titles(LentStore, bool);

impl TitleReadPort for Titles {
    type Application = LentStore;
    type Reads = FixtureReads;

    fn logs(&self) -> AgentLogs<'_, LentStore, FixtureReads> {
        self.0.logs()
    }

    fn bounded_title_reads(&self) -> bool {
        self.1
    }
}

/// The first turn of the Agent and a second one that is still open at its last row.
fn long_log(agent: &Agent) -> Vec<Document> {
    let mut log = first_turn(agent);
    log.extend((6..=agent.conversation.last_seq).map(|seq| {
        let kind = match seq {
            6 => AgentLogKind::TurnStarted {
                turn_sequence: 6,
                model: None,
                origin_key: None,
            },
            _ => AgentLogKind::AgentMessage {
                content: "more".into(),
            },
        };
        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: "2026-12-31T00:01:00Z".into(),
            kind,
        };
        log_document(&entry).unwrap()
    }));
    log
}

#[tokio::test]
async fn a_title_is_read_from_the_proven_prefix_or_from_the_whole_log() {
    const AGENT: &str = "find agents out";
    const LOG: &str = "find agent_log out";
    let agent = agent_at(5);
    let log = first_turn(&agent);
    let row = |last, proof| {
        let mut row = row(last, proof);
        row.insert("document_schema_version", 1_i64);
        row
    };
    let (store, server) = LentStore::played(true).await;
    let core = CoreStore::new(store.client.database(DATABASE));
    let whole = Titles(store.clone(), false);
    let short = Titles(store, true);
    let read = async |titles: &Titles, rows: &[&Document], logs: &[&[Document]]| {
        {
            let mut server = server.lock().unwrap();
            server.finds.clear();
            for row in rows {
                server.find("agents", page(vec![Document::clone(row)]));
            }
            for log in logs {
                server.find("agent_log", page(log.to_vec()));
            }
        }
        let read = core.agent_title_transcript(titles, &agent.id);
        // A request handler runs this read, so it must be able to move between threads.
        let read: Pin<Box<dyn Future<Output = _> + Send + '_>> = Box::pin(read);
        let read = read.await.map(|title| {
            title.map(|title| {
                let question = title.owner_message().to_owned();
                (title.turn_sequence(), question)
            })
        });
        (read, steps(&server))
    };
    let title = Ok(Some((2, "question".to_owned())));

    // Without a proof every reader takes the whole log of the unchanged Agent.
    let stored = row(5, None);
    let same = [&stored; 3];
    let (read_whole, asked) = read(&whole, &same, &[&log]).await;
    assert_eq!(
        (read_whole, asked),
        (title.clone(), vec![AGENT.into(), AGENT.into(), LOG.into()])
    );
    // A log that fits in the prefix is read as a whole by every reader.
    let (fitting, asked) = read(&short, &same, &[&log]).await;
    assert_eq!(fitting, title);
    assert_eq!(asked, [AGENT, AGENT, LOG]);

    // A longer log without a proof is left to the complete reader.
    let long = agent_at(201);
    let rows = long_log(&long);
    let (prefix, last) = rows.split_at(200);
    let (fallback, asked) = read(&short, &[&row(201, None); 3], &[&rows]).await;
    assert_eq!(fallback, title);
    assert_eq!(asked, [AGENT, AGENT, AGENT, LOG]);

    // A proven log answers from its first rows, after its last row has been checked and no row was
    // found behind it.
    let mut proof = integrity(&long, 201, true);
    let head = RawDocumentBuf::try_from(&last[0]).unwrap();
    proof.head_hash = hash_raw(head.as_bytes());
    let proven = row(201, Some(proof));
    let (first_rows, asked) = read(&short, &[&proven; 2], &[last, &[], prefix]).await;
    assert_eq!(first_rows, title);
    assert_eq!(asked, [AGENT, AGENT, LOG, LOG, LOG]);
    let (missing_row, _) = read(&short, &[&proven; 2], &[last, &[], &prefix[1..]]).await;
    assert_eq!(missing_row, Err(AgentTitleStoreError::SequenceConflict));
    let (row_behind, asked) = read(&short, &[&proven; 2], &[last, last, prefix]).await;
    assert_eq!(row_behind, Err(AgentTitleStoreError::Corrupt));
    assert_eq!(asked, [AGENT, AGENT, LOG, LOG]);

    // The log must still belong to the Agent that was read, and to its first place.
    let (changed, asked) = read(&whole, &[&stored, &row(6, None)], &[&log]).await;
    assert_eq!(changed, Err(AgentTitleStoreError::SequenceConflict));
    assert_eq!(asked, [AGENT, AGENT]);
    let mut elsewhere = agent.clone();
    elsewhere.workspace_id = WorkspaceId("another-workspace".into());
    let (foreign, _) = read(&whole, &same, &[&first_turn(&elsewhere)]).await;
    assert_eq!(foreign, Err(AgentTitleStoreError::Corrupt));

    // An Agent without an answer has no title, and a segmented one is never scanned.
    let (absent, _) = read(&whole, &[], &[&log]).await;
    assert_eq!(absent, Err(AgentTitleStoreError::NotFound));
    let (segmented, asked) = read(&whole, &[&in_segments(stored.clone())], &[&log]).await;
    assert!(segmented.is_err());
    assert!(!asked.contains(&LOG.to_owned()), "{asked:?}");

    server.lock().unwrap().finds.clear();
    let untitled = core.agent_title::<FixtureReads>(&agent.id);
    assert_eq!(untitled.await.err(), Some(AgentTitleStoreError::NotFound));
    server.lock().unwrap().find("agents", page(vec![stored]));
    let untitled = core.agent_title::<FixtureReads>(&agent.id).await;
    assert!(untitled.unwrap().is_none());
}
