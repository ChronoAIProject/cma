use super::{
    agent_log_legacy_proof::{agent_at, LentStore},
    agent_log_window::refusal,
    scripted_server::{accepted, found, server, Commands},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_reads::{integrity::ReadHead, read_bound_prefix},
    agent_log_store::{
        command_points, point, point_at, rules::*, verify_command_at, visit_head, visit_page,
    },
};
use layer2_core::{
    ids::{AgentCommandId, AgentId, WorkspaceId},
    sandbox::{
        agent_io::CommandOutputBinding, store::SandboxStoreError, Agent, AgentLogEntry,
        AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    },
};
use mongodb::bson::{doc, Bson, Document};

const AT: &str = "2026-12-31T00:00:00Z";

/// Row `seq` of this Agent. The second row fences a command and the third starts its turn.
fn row(agent: &Agent, seq: u64) -> AgentLogEntry {
    let kind = match seq {
        1 => AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
        2 => AgentLogKind::OperationDeliveryChanged {
            operation_sequence: 2,
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
        },
        3 => AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: Some("command:command".into()),
            model: None,
        },
        _ => AgentLogKind::Deleted,
    };
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: AT.into(),
        kind,
    }
}

fn stored(agent: &Agent, rows: &[u64]) -> Vec<Document> {
    let rows = rows.iter().map(|seq| log_document(&row(agent, *seq)));
    rows.collect::<Result<_, _>>().unwrap()
}

/// The creation row of another Workspace.
fn moved(agent: &Agent) -> AgentLogEntry {
    let mut other = agent.clone();
    other.workspace_id = WorkspaceId("another-workspace".into());
    row(&other, 1)
}

/// A row of another Agent.
fn foreign(agent: &Agent, seq: u64) -> Document {
    let mut row = row(agent, seq);
    row.agent_id = AgentId("another-agent".into());
    log_document(&row).unwrap()
}

/// A store whose server holds this Agent and answers each read of its log with these rows.
async fn holding(agent: Option<&Agent>, rows: Vec<Document>) -> (LentStore, Commands) {
    reading(agent, rows.clone(), rows).await
}

/// The same store, whose server answers the read of single rows with `points` and a scan with `log`.
async fn reading(
    agent: Option<&Agent>,
    points: Vec<Document>,
    log: Vec<Document>,
) -> (LentStore, Commands) {
    let last = agent.map(
        |agent| doc! {"document_schema_version": 1_i64, "last": agent.conversation.last_seq as i64},
    );
    let (client, commands) = server(move |name, command| match name {
        "find" if command.get_str("find").is_ok_and(|on| on == "agents") => found(last.clone()),
        "find" => {
            let filter = command.get_document("filter").unwrap();
            let single = filter
                .get_document("seq")
                .is_ok_and(|seq| seq.contains_key("$in"));
            found(if single { points.clone() } else { log.clone() })
        }
        _ => accepted(),
    })
    .await;
    (LentStore::on(client, "cma", false), commands)
}

/// The reads of the log that the server got.
fn reads(commands: &Commands) -> Vec<Document> {
    let commands = commands.lock().unwrap();
    let log = |command: &&Document| command.get_str("find").is_ok_and(|on| on == "agent_log");
    commands.iter().filter(log).cloned().collect()
}

type Page = (u64, u64, u16, bool);

/// Visit one page below this head and return the positions that the visitor saw.
async fn visit(
    store: &LentStore,
    agent: &Agent,
    head: Option<&ReadHead>,
    page: Page,
) -> (Vec<u64>, &'static str) {
    let mut session = store.client.start_session().await.unwrap();
    let mut seen = vec![];
    let mut visitor = |row: AgentLogEntry| {
        seen.push(row.seq);
        Ok(())
    };
    let read = visit_head(
        store.logs(),
        &agent.id,
        head,
        page,
        &mut session,
        &mut visitor,
    )
    .await;
    (seen, refusal(read))
}

#[tokio::test]
async fn a_visit_starts_and_ends_inside_the_captured_log() {
    assert_eq!(visit_span(4, 9, 3, false, Some(9)), Some((4, 7)));
    assert_eq!(visit_span(4, 9, 3, true, Some(9)), Some((3, 7)));
    assert_eq!(visit_span(0, 9, 200, true, Some(9)), Some((0, 9)));
    assert_eq!(visit_span(9, 10, 1, false, Some(9)), None);
    assert_eq!(visit_span(12, 12, 1, false, Some(9)), None);
    assert_eq!(visit_span(5, 4, 1, false, Some(9)), None);
    assert_eq!(visit_span(0, 0, 1, true, None), Some((0, 0)));
    assert_eq!(visit_span(0, 1, 1, false, None), None);
    let last = u64::MAX;
    let span = visit_span(last - 1, last, 200, false, Some(last));
    assert_eq!(span, Some((last - 1, last)));

    // An unproved log is scanned from its start. Only the visited rows reach the visitor.
    let agent = agent_at(4);
    let head = ReadHead::from_agent(&agent, false);
    let (store, _) = holding(Some(&agent), stored(&agent, &[1, 2, 3, 4])).await;
    let cases: [(Page, &[u64], &str); 9] = [
        ((0, 4, 200, false), &[1, 2, 3, 4], "read"),
        ((1, 3, 8, false), &[2, 3], "read"),
        ((0, 4, 3, false), &[1, 2, 3], "read"),
        ((2, 4, 1, true), &[2, 3], "read"),
        ((0, 2, 9, true), &[1, 2], "read"),
        ((4, 4, 1, false), &[], "read"),
        ((4, 4, 1, true), &[4], "read"),
        ((3, 5, 9, false), &[], "changed"),
        ((5, 5, 1, false), &[], "changed"),
    ];
    for (page, rows, expected) in cases {
        let (seen, read) = visit(&store, &agent, Some(&head), page).await;
        assert_eq!((seen.as_slice(), read), (rows, expected), "{page:?}");
    }
    let absent = visit(&store, &agent, None, (0, 0, 1, false)).await;
    assert_eq!(absent, (vec![], "read"));
    let absent = visit(&store, &agent, None, (0, 1, 1, false)).await;
    assert_eq!(absent, (vec![], "changed"));

    // The refusal of a visitor ends the visit.
    let mut session = store.client.start_session().await.unwrap();
    let mut calls = 0;
    let mut visitor = |_: AgentLogEntry| {
        calls += 1;
        Err(SandboxStoreError::CaptureAdvanced)
    };
    let page = (0, 4, 9, false);
    let id = &agent.id;
    let read = visit_head(
        store.logs(),
        id,
        Some(&head),
        page,
        &mut session,
        &mut visitor,
    )
    .await;
    assert_eq!(read, Err(SandboxStoreError::CaptureAdvanced));
    assert_eq!(calls, 1);

    let (store, _) = holding(Some(&agent), stored(&agent, &[1, 2, 3])).await;
    let read = visit(&store, &agent, Some(&head), (1, 4, 9, false)).await;
    assert_eq!(read, (vec![2, 3], "changed"));
    // The foreign creation row lies before the visit and is still refused.
    let mut rows = stored(&agent, &[1, 2, 3, 4]);
    rows[0] = log_document(&moved(&agent)).unwrap();
    let (store, _) = holding(Some(&agent), rows).await;
    let read = visit(&store, &agent, Some(&head), (1, 2, 9, false)).await;
    assert_eq!(read, (vec![], "corrupt"));
}

#[tokio::test]
async fn a_page_is_checked_before_its_snapshot() {
    let agent = agent_at(4);
    let store = LentStore::new(true).await;
    let page = async |store: &LentStore, after, through, limit| {
        let mut seen = vec![];
        let mut visitor = |row: AgentLogEntry| {
            seen.push(row.seq);
            Ok(())
        };
        let id = &agent.id;
        let read = visit_page(store.logs(), id, after, through, limit, false, &mut visitor).await;
        (seen, refusal(read))
    };
    for (after, through, limit, expected) in [
        (0, 4, 0, "invalid"),
        (0, 4, 201, "invalid"),
        (3, 2, 1, "invalid"),
        (0, 4, 200, "unavailable"),
    ] {
        let read = page(&store, after, through, limit).await;
        assert_eq!(read, (vec![], expected));
    }

    // One snapshot reads the head and its rows.
    let (store, _) = holding(Some(&agent), stored(&agent, &[1, 2, 3, 4])).await;
    assert_eq!(page(&store, 1, 3, 8).await, (vec![2, 3], "read"));
    assert_eq!(page(&store, 1, 5, 8).await, (vec![], "changed"));
    let (store, _) = holding(None, vec![]).await;
    assert_eq!(page(&store, 0, 0, 8).await, (vec![], "read"));
    assert_eq!(page(&store, 0, 1, 8).await, (vec![], "changed"));
}

#[tokio::test]
async fn a_proved_visit_reads_only_its_interval() {
    let agent = agent_at(4);
    let head = ReadHead::from_agent(&agent, true);
    let page = (1, 3, 9, false);
    let (store, commands) = holding(Some(&agent), stored(&agent, &[2, 3])).await;
    let read = visit(&store, &agent, Some(&head), page).await;
    assert_eq!(read, (vec![2, 3], "read"));
    let sent = reads(&commands);
    let [query] = sent.as_slice() else {
        panic!("one read: {sent:?}")
    };
    let filter = doc! {"agent_id": agent.id.as_str(), "seq": {"$gt": 1_i64, "$lte": 3_i64}};
    assert_eq!(query.get_document("filter").unwrap(), &filter);
    assert_eq!(query.get_document("sort").unwrap(), &doc! {"seq": 1});
    assert_eq!(query.get("batchSize"), Some(&Bson::Int32(64)));

    let damaged = doc! {"_id": "damaged"};
    let cases: [(Vec<Document>, &[u64], &str); 6] = [
        (stored(&agent, &[2]), &[2], "changed"),
        (stored(&agent, &[2, 4]), &[2], "changed"),
        (stored(&agent, &[3, 2]), &[], "changed"),
        (stored(&agent, &[2, 3, 4]), &[2, 3, 4], "changed"),
        (vec![foreign(&agent, 2)], &[], "changed"),
        (vec![damaged], &[], "corrupt"),
    ];
    for (index, (rows, seen, expected)) in cases.into_iter().enumerate() {
        let (store, _) = holding(Some(&agent), rows).await;
        let read = visit(&store, &agent, Some(&head), page).await;
        assert_eq!((read.0.as_slice(), read.1), (seen, expected), "{index}");
    }
}

#[tokio::test]
async fn a_point_is_read_only_inside_the_captured_log() {
    for (sequence, inside) in [(0, false), (1, true), (4, true), (5, false)] {
        assert_eq!(position_in_log(sequence, 4), inside);
    }
    let agent = agent_at(4);
    let id = &agent.id;
    let store = LentStore::new(true).await;
    assert_eq!(point(store.logs(), id, 0).await, Ok(None));
    assert_eq!(refusal(point(store.logs(), id, 2).await), "unavailable");
    let (store, _) = holding(None, vec![]).await;
    assert_eq!(point(store.logs(), id, 2).await, Ok(None));

    let (store, commands) = holding(Some(&agent), stored(&agent, &[2])).await;
    assert_eq!(point(store.logs(), id, 2).await, Ok(Some(row(&agent, 2))));
    let filter = doc! {"agent_id": id.as_str(), "seq": 2_i64};
    assert_eq!(reads(&commands)[0].get_document("filter").unwrap(), &filter);
    assert_eq!(point(store.logs(), id, 5).await, Ok(None));
    assert_eq!(reads(&commands).len(), 1);

    let head = ReadHead::from_agent(&agent, false);
    let moved = log_document(&moved(&agent)).unwrap();
    for (rows, sequence, expected) in [
        (vec![], 2, "read"),
        (stored(&agent, &[3]), 2, "changed"),
        (vec![foreign(&agent, 2)], 2, "changed"),
        (vec![moved], 1, "corrupt"),
    ] {
        let missing = rows.is_empty();
        let (store, _) = holding(Some(&agent), rows).await;
        let mut session = store.client.start_session().await.unwrap();
        let read = point_at(store.logs(), id, sequence, &head, &mut session).await;
        assert_eq!(missing, read == Ok(None));
        assert_eq!(refusal(read), expected);
    }
}

fn binding(agent: &Agent, turn: u64) -> CommandOutputBinding {
    CommandOutputBinding {
        agent_id: agent.id.clone(),
        command_id: AgentCommandId("command".into()),
        operation_sequence: 2,
        turn_sequence: turn,
        fenced_at: AT.into(),
        operation: AgentOperationKind::SendMessage,
    }
}

#[tokio::test]
async fn a_command_reads_only_its_operation_and_its_turn() {
    let found = Some(&());
    for (owner, sequence, operation, turn, expected) in [
        ("agt", 3, (3, None), (4, None), CommandRow::Operation),
        ("agt", 4, (3, found), (4, None), CommandRow::Turn),
        ("agt", 3, (3, found), (3, None), CommandRow::Turn),
        ("agt", 3, (3, found), (4, None), CommandRow::Other),
        ("agt", 4, (3, None), (4, found), CommandRow::Other),
        ("agt", 5, (3, None), (4, None), CommandRow::Other),
        ("other", 3, (3, None), (4, None), CommandRow::Other),
    ] {
        assert_eq!(
            command_row("agt", owner, sequence, operation, turn),
            expected
        );
    }

    let agent = agent_at(4);
    let both = (Some(row(&agent, 2)), Some(row(&agent, 3)));
    for rows in [[2, 3], [3, 2]] {
        let (store, commands) = holding(Some(&agent), stored(&agent, &rows)).await;
        let points = command_points(store.logs(), &binding(&agent, 3)).await;
        assert_eq!(points.as_ref(), Ok(&both));
        let sent = &reads(&commands)[0];
        let filter = doc! {"agent_id": agent.id.as_str(), "seq": {"$in": [2_i64, 3_i64]}};
        assert_eq!(sent.get_document("filter").unwrap(), &filter);
        assert_eq!(sent.get("limit"), Some(&Bson::Int64(3)));
    }
    // A turn beyond the captured log is not asked for.
    let (store, commands) = holding(Some(&agent), stored(&agent, &[2])).await;
    let points = command_points(store.logs(), &binding(&agent, 5)).await;
    assert_eq!(points, Ok((both.0.clone(), None)));
    let filter = doc! {"agent_id": agent.id.as_str(), "seq": {"$in": [2_i64]}};
    assert_eq!(reads(&commands)[0].get_document("filter").unwrap(), &filter);
    let (store, _) = holding(None, vec![]).await;
    let points = command_points(store.logs(), &binding(&agent, 3)).await;
    assert_eq!(points, Ok((None, None)));

    let head = ReadHead::from_agent(&agent, false);
    for (rows, expected) in [
        (stored(&agent, &[2, 3]), "read"),
        (stored(&agent, &[2]), "mismatch"),
        (stored(&agent, &[3]), "mismatch"),
        (stored(&agent, &[2, 3, 4]), "changed"),
        (stored(&agent, &[2, 2]), "changed"),
        (vec![foreign(&agent, 2)], "changed"),
    ] {
        let log = [1, 2, 3, 4].map(|seq| row(&agent, seq));
        let (store, _) = reading(Some(&agent), rows, stored(&agent, &[1, 2, 3, 4])).await;
        let command = binding(&agent, 3);
        let mut session = store.client.start_session().await.unwrap();
        let turn = verify_command_at(store.logs(), &command, &head, &mut session).await;
        assert_eq!(turn.is_ok(), turn == Ok(row(&agent, 3)));
        assert_eq!(refusal(turn), expected);

        // The prefix of a command is read only after the same check.
        let prefix = read_bound_prefix(store.logs(), &agent, &command).await;
        assert_eq!(prefix.is_ok(), prefix.as_deref() == Ok(log.as_slice()));
        assert_eq!(refusal(prefix), expected);
    }
}
