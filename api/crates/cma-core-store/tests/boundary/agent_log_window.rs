use super::{
    agent_log_legacy_proof::{agent_at, FixtureReads, LentStore},
    played_server::{page as answer, refused, Server},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_reads::{
        integrity::{
            read_head, read_response_head, validate_lineage, validate_prefix, LogReadIntegrity,
            ReadHead,
        },
        read_answer_range, read_bound_prefix, read_bounded, read_prefix_with_tail, read_window,
        read_with_integrity,
        rules::*,
        snapshot_session,
    },
    agent_log_segments::log_store::AgentLogs,
};
use layer2_core::{
    ids::{AgentCommandId, AgentId, WorkspaceId},
    sandbox::{
        agent_io::CommandOutputBinding,
        store::{SandboxStoreError, MAX_PAGE_SIZE},
        Agent, AgentLogEntry, AgentLogKind, AgentOperationKind,
    },
};
use mongodb::ClientSession;

pub(super) fn refusal<T>(result: Result<T, SandboxStoreError>) -> &'static str {
    match result {
        Ok(_) => "read",
        Err(SandboxStoreError::InvalidPage) => "invalid",
        Err(SandboxStoreError::Unavailable(_)) => "unavailable",
        Err(SandboxStoreError::CommandOutputMismatch) => "mismatch",
        Err(SandboxStoreError::SequenceConflict) => "changed",
        Err(SandboxStoreError::Corrupt(_)) => "corrupt",
        Err(_) => "other",
    }
}

#[test]
fn public_window_bounds_preserve_empty_and_high_water_semantics() {
    let cases = [
        (
            Window::Page {
                after: u64::MAX,
                limit: 200,
            },
            100,
            Some((100, 100)),
        ),
        (
            Window::Page {
                after: 99,
                limit: 200,
            },
            100,
            Some((99, 100)),
        ),
        (
            Window::Range {
                after: u64::MAX,
                through: u64::MAX,
                limit: 1,
            },
            0,
            Some((u64::MAX, u64::MAX)),
        ),
        (
            Window::Range {
                after: 99,
                through: u64::MAX,
                limit: 1,
            },
            100,
            Some((99, 100)),
        ),
        (
            Window::Range {
                after: 99,
                through: 101,
                limit: 2,
            },
            100,
            None,
        ),
        (Window::Prefix { through: 0 }, 0, Some((0, 0))),
        (Window::Prefix { through: 1 }, 0, None),
    ];
    for (window, head, expected) in cases {
        assert!(permits_window(window, MAX_PAGE_SIZE));
        assert_eq!(window_bounds(window, head), expected);
    }
    for window in [
        Window::Page { after: 0, limit: 0 },
        Window::Page {
            after: 0,
            limit: MAX_PAGE_SIZE + 1,
        },
        Window::Range {
            after: 2,
            through: 1,
            limit: 1,
        },
    ] {
        assert!(!permits_window(window, MAX_PAGE_SIZE));
    }
}

#[test]
fn a_window_keeps_its_bounds_and_order() {
    let page = Window::Page { after: 4, limit: 2 };
    let range = Window::Range {
        after: 4,
        through: 6,
        limit: 9,
    };
    let kept = |window, count| {
        let mut rows = vec![];
        for sequence in 1..=count {
            if keeps_row(window, sequence, rows.len() as u64) {
                rows.push(sequence);
            }
        }
        rows
    };
    assert_eq!(kept(page, 9), [5, 6]);
    assert_eq!(kept(range, 9), [5, 6]);
    assert_eq!(kept(Window::Prefix { through: 3 }, 9), [1, 2, 3]);
    assert!(window_complete(3, 4, 7) && !window_complete(2, 4, 7) && !window_complete(0, 7, 4));

    assert_eq!(window_source(Some(&2), false), WindowSource::Segmented(&2));
    assert_eq!(window_source(None::<&u8>, true), WindowSource::Proved);
    assert_eq!(window_source(None::<&u8>, false), WindowSource::Unproved);
    assert_eq!(
        compatibility_rows(10, 266, 256),
        CompatibilityRows::Read(256)
    );
    assert_eq!(
        compatibility_rows(10, 267, 256),
        CompatibilityRows::Exceeded
    );
    assert_eq!(compatibility_rows(10, 9, 256), CompatibilityRows::Invalid);

    assert!(next_row("agt", "agt", 7, 4, 2));
    assert!(!next_row("agt", "other", 7, 4, 2) && !next_row("agt", "agt", 8, 4, 2));
    assert_eq!(charge_row(60, 40, 100), Some(100));
    assert_eq!(charge_row(60, 41, 100), None);
    assert_eq!(charge_row(60, 41, usize::MAX), Some(60));
    assert_eq!(answer_range_end(10, 5, 200, 15), Some(15));
    assert_eq!(answer_range_end(10, 6, 200, 15), None);
    assert_eq!(answer_range_end(u64::MAX, 1, 200, u64::MAX), None);
    assert!(command_in_prefix("agt", "agt", 5, 5));
    assert!(!command_in_prefix("agt", "other", 5, 5) && !command_in_prefix("agt", "agt", 6, 5));
}

#[tokio::test]
async fn a_public_window_refuses_before_its_snapshot() {
    let store = LentStore::new(true).await;
    let agent = agent_at(4);
    let window = |limit| Window::Page { after: 0, limit };
    assert_eq!(
        refusal(read_window(store.logs(), &agent.id, window(0)).await),
        "invalid"
    );
    assert_eq!(
        refusal(read_window(store.logs(), &agent.id, window(9)).await),
        "unavailable"
    );
    assert_eq!(
        refusal(read_prefix_with_tail(store.logs(), &agent).await),
        "unavailable"
    );
    for (limit, expected) in [(0, "invalid"), (5, "invalid"), (4, "unavailable")] {
        let read = read_answer_range(store.logs(), &agent, 0, limit, usize::MAX).await;
        assert_eq!(refusal(read), expected);
    }
    for (id, turn, expected) in [
        (agent.id.clone(), 4, "unavailable"),
        (agent.id.clone(), 5, "mismatch"),
        (AgentId("another-agent".into()), 4, "mismatch"),
    ] {
        let binding = CommandOutputBinding {
            agent_id: id,
            command_id: AgentCommandId("command".into()),
            operation_sequence: 1,
            turn_sequence: turn,
            fenced_at: "2026-12-31T00:00:00Z".into(),
            operation: AgentOperationKind::SendMessage,
        };
        assert_eq!(
            refusal(read_bound_prefix(store.logs(), &agent, &binding).await),
            expected
        );
    }

    let mut session = store.session().await;
    assert_eq!(refusal(snapshot_session(store.logs()).await), "read");
    let head = ReadHead::from_agent(&agent, true);
    assert!(head.prefix_proved && head.segmented.is_none() && head.last_seq == 4);
    let read = read_bounded(store.logs(), &agent.id, 2, 2, &head, &mut session, 1, true).await;
    assert_eq!(read, Ok(Some(vec![])), "an empty interval needs no read");
    let read = read_bounded(store.logs(), &agent.id, 2, 4, &head, &mut session, 1, true).await;
    assert_eq!(refusal(read), "unavailable");
    let read = read_head(store.logs(), &agent.id, &mut session, Some(&agent), true).await;
    assert_eq!(refusal(read), "unavailable");
    assert_eq!(
        refusal(read_response_head(store.logs(), &agent.id, &mut session).await),
        "unavailable"
    );
}

#[tokio::test]
async fn an_absent_agent_is_not_found_by_its_response_reader() {
    let (store, server) = LentStore::played(true).await;
    let agent = agent_at(4);
    let mut session = store.session().await;
    let read = read_response_head(store.logs(), &agent.id, &mut session).await;
    assert!(matches!(read, Err(SandboxStoreError::NotFound)));
    let read = read_head(store.logs(), &agent.id, &mut session, None, true).await;
    assert!(
        matches!(read, Ok(None)),
        "the shared reader only reports it"
    );
    server.lock().unwrap().find("agents", refused());
    let read = read_response_head(store.logs(), &agent.id, &mut session).await;
    assert_eq!(refusal(read), "unavailable");
}

#[test]
fn a_prefix_accepts_only_a_later_log_of_its_agent() {
    let agent = agent_at(4);
    assert!(validate_prefix(&agent_at(4), &agent).is_ok());
    assert!(validate_prefix(&agent_at(9), &agent).is_ok());
    assert_eq!(refusal(validate_prefix(&agent_at(3), &agent)), "changed");
    let mut moved = agent_at(9);
    moved.workspace_id = WorkspaceId("another-workspace".into());
    assert_eq!(refusal(validate_prefix(&moved, &agent)), "changed");
    let mut reused = agent_at(9);
    reused.created_at = "2026-12-30T00:00:00Z".into();
    assert_eq!(refusal(validate_prefix(&reused, &agent)), "changed");

    let entry = |seq| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let head = ReadHead::from_agent(&agent, false);
    assert!(head.validate_lineage(&entry(1)).is_ok());
    assert_eq!(refusal(head.validate_lineage(&entry(2))), "corrupt");
    let foreign = validate_lineage(&entry(1), &moved.workspace_id, agent.creation_worktree_id());
    assert_eq!(refusal(foreign), "corrupt");
}

/// The head of an Agent whose legacy log has no proof.
struct UnprovedHead(Agent);

#[async_trait::async_trait]
impl<'s> LogReadIntegrity<AgentLogs<'s, LentStore, FixtureReads>> for UnprovedHead {
    async fn read_head(
        &self,
        _: &AgentLogs<'s, LentStore, FixtureReads>,
        id: &AgentId,
        _: &mut ClientSession,
    ) -> Result<Option<ReadHead>, SandboxStoreError> {
        assert_eq!(*id, self.0.id);
        Ok(Some(ReadHead::from_agent(&self.0, false)))
    }
}

/// Prepare these log rows as the answer to the next scan.
fn stored(server: &Server, rows: &[AgentLogEntry]) {
    let rows = rows.iter().map(|row| log_document(row).unwrap()).collect();
    server.lock().unwrap().find("agent_log", answer(rows));
}

#[tokio::test]
async fn a_scanned_window_checks_every_row_and_keeps_its_own() {
    let agent = agent_at(4);
    let row = |seq, workspace: &WorkspaceId| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: if seq == 1 {
            AgentLogKind::Created {
                workspace_id: workspace.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
            }
        } else {
            AgentLogKind::Deleted
        },
    };
    let head = UnprovedHead(agent.clone());
    let (store, server) = LentStore::played(true).await;
    let mut rows: Vec<_> = (1..=4).map(|seq| row(seq, &agent.workspace_id)).collect();
    let page = |after, limit| Window::Page { after, limit };
    let range = |after, through, limit| Window::Range {
        after,
        through,
        limit,
    };
    for (window, first, last) in [
        (page(0, 2), 1, 2),
        (page(1, 2), 2, 3),
        (page(3, 2), 4, 4),
        (range(1, 3, 8), 2, 3),
        (range(0, 4, 3), 1, 3),
        (Window::Prefix { through: 2 }, 1, 2),
        (Window::Prefix { through: 4 }, 1, 4),
    ] {
        stored(&server, &rows);
        let read = read_with_integrity(store.logs(), &agent.id, window, &head).await;
        assert_eq!(read.unwrap(), rows[first - 1..last], "{window:?}");
    }
    let refused = async |rows: &[AgentLogEntry], window| {
        stored(&server, rows);
        refusal(read_with_integrity(store.logs(), &agent.id, window, &head).await)
    };
    assert_eq!(refused(&rows[..3], page(0, 4)).await, "changed");
    // The foreign creation row lies before the window and is still refused.
    rows[0] = row(1, &WorkspaceId("another-workspace".into()));
    assert_eq!(refused(&rows, page(1, 1)).await, "corrupt");
}
