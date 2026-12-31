use cma_core_store::agent_title_state::mutation::rules::Source;
use cma_core_store::agent_titles::{map_store_error, rules::*, snapshot_session};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentTitleStoreError, SandboxLifecycleBlocker, SandboxQuotaUsage,
    SandboxStatus,
};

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
