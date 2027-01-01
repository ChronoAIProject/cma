//! One search for due Agent work, with the calls that the application adds.
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_failure_pacing::{discovery::DiscoveryContext, StoredReaders},
    agent_worker_store::due_work::{rules::*, *},
};
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::store::{
        AgentConnectionRecoveryCandidate, AgentWorkDiscovery, Page, SandboxStoreError,
        StartupWorkFilter, MAX_PAGE_SIZE,
    },
    sandbox_shard_id, AgentId, SandboxId,
};
use mongodb::bson::{doc, Bson, Document};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const NOW: &str = "2026-09-05T00:00:00Z";
const LATE: &str = "the owned search ended late";

thread_local! {
    /// The counted reads of this test: a name when a read begins, `row` and `complete`.
    static COUNTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn note(step: &str) {
    COUNTED.with_borrow_mut(|steps| steps.push(step.into()));
}

fn counted() -> Vec<String> {
    COUNTED.take()
}

/// What the application of these tests knows and was told.
#[derive(Default)]
struct Application {
    known_empty: bool,
    calls: Mutex<Vec<String>>,
}

impl Application {
    fn call(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }
}

fn source<'a>(
    application: &'a Application,
    core: &'a cma_core_store::CoreStore,
    owned: Option<ReadOwnedWork<Application>>,
    hints_active: bool,
) -> DueWorkSource<'a, Application, ()> {
    DueWorkSource {
        store: application,
        core,
        known_empty: |application| {
            Box::pin(async move {
                application.call("known empty");
                application.known_empty
            })
        },
        observed: |application, empty| application.call(format!("observed {empty}")),
        owned,
        hints_active,
        late: LATE,
        context: |_| DiscoveryContext {
            inspection_park: false,
            ownership_hints: false,
            hint_time: Bson::String("$$NOW".into()),
            readers: StoredReaders {
                agent: |_| unreachable!("a search decodes no Agent"),
                versions: |_, query| query,
            },
        },
        count: RowCount {
            begin: |collection| note(collection),
            next: |(), cursor| {
                Box::pin(async move {
                    let row = cursor.advance().await?;
                    let row = row.then(|| cursor.deserialize_current()).transpose()?;
                    if row.is_some() {
                        note("row");
                    }
                    Ok(row)
                })
            },
            complete: |()| note("complete"),
        },
    }
}

/// An owned search that finds one Agent named after its own arguments.
const OWNED: ReadOwnedWork<Application> = |application, now, limit, filter| {
    Box::pin(async move {
        let holds = filter.receiver_holds.len();
        application.call(format!("owned {now} {limit} {holds}"));
        Ok(vec![AgentId("agent-owned".into())])
    })
};

/// The peer has work in these arms, and answers a search with these rows.
async fn peer(due: bool, rows: Vec<Document>) -> Peer {
    Peer::start(move |command| {
        if command.contains_key("find") {
            let filter = command.get_document("filter").unwrap();
            let asks_due = filter.contains_key("work_ready_at");
            let found_one = due && asks_due;
            return found(command, Vec::from_iter(found_one.then(|| doc! {"_id": 1})));
        }
        found(command, rows.clone())
    })
    .await
}

fn names(commands: &[Document]) -> Vec<&str> {
    let names = commands.iter().map(|command| command.keys().next());
    names.map(|name| name.unwrap().as_str()).collect()
}

fn ids(names: &[&str]) -> Vec<AgentId> {
    names.iter().map(|id| AgentId((*id).into())).collect()
}

#[tokio::test]
async fn only_a_search_for_every_agent_uses_the_hint() {
    let (none, held) = (BTreeSet::new(), BTreeSet::from([SandboxId("held".into())]));
    let one = SandboxId("one".into());
    let cooling = BTreeMap::new();
    let filters = [
        (StartupWorkFilter::All, StartupReach::Every),
        (StartupWorkFilter::Exclude(&held), StartupReach::Without),
        (StartupWorkFilter::Probe(&one), StartupReach::One),
    ];
    let peer = peer(false, Vec::new()).await;
    let core = peer.store();
    for (startup, reach) in filters {
        assert_eq!(startup_reach(startup), reach);
        for cooldowns in [None, Some(&cooling)] {
            let every = reach == StartupReach::Every && cooldowns.is_none();
            assert_eq!(search_unrestricted(reach, cooldowns.is_some()), every);
            let filter = AgentWorkDiscovery {
                acquisition_cooldowns: cooldowns,
                ..AgentWorkDiscovery::new(&none, startup)
            };
            let application = Application::default();
            let source = source(&application, &core, Some(OWNED), false);
            let work = due_agent_work(&source, NOW, 7, filter).await;
            assert_eq!(work, Ok(ids(&["agent-owned"])));
            let owned = format!("owned {NOW} 7 0");
            let expected: Vec<&str> = if every {
                vec!["known empty", owned.as_str(), "observed false"]
            } else {
                vec![owned.as_str()]
            };
            assert_eq!(*application.calls.lock().unwrap(), expected);
        }
    }
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn only_a_known_empty_collection_ends_the_search() {
    for reach in [
        StartupReach::Every,
        StartupReach::Without,
        StartupReach::One,
    ] {
        for (cooldowns, known) in [(false, true), (false, false), (true, true), (true, false)] {
            let ends = reach == StartupReach::Every && !cooldowns && known;
            assert_eq!(search_is_empty(reach, cooldowns, known), ends);
        }
    }
    // A search that leaves a startup out neither asks for the hint nor ends with it.
    let (none, held) = (BTreeSet::new(), BTreeSet::from([SandboxId("held".into())]));
    let filter = AgentWorkDiscovery::new(&none, StartupWorkFilter::Exclude(&held));
    let peer = peer(true, vec![doc! {"_id": "agent-a"}]).await;
    let core = peer.store();
    let application = Application {
        known_empty: true,
        ..Application::default()
    };
    let source = source(&application, &core, None, false);
    let found = due_agent_work(&source, NOW, 7, filter).await;
    assert_eq!(found, Ok(ids(&["agent-a"])));
    assert!(application.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_known_empty_collection_is_not_searched() {
    let none = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&none, StartupWorkFilter::All);
    let peer = peer(true, vec![doc! {"_id": "agent-a"}]).await;
    let core = peer.store();
    let application = Application {
        known_empty: true,
        ..Application::default()
    };
    for owned in [None, Some(OWNED)] {
        let source = source(&application, &core, owned, true);
        assert_eq!(
            due_agent_work(&source, NOW, 7, filter).await,
            Ok(Vec::new())
        );
    }
    let asked = ["known empty"; 2];
    assert_eq!(*application.calls.lock().unwrap(), asked);
    // The limit is checked first.
    for limit in [0, MAX_PAGE_SIZE + 1] {
        let source = source(&application, &core, None, false);
        let refused = due_agent_work(&source, NOW, limit, filter).await;
        assert_eq!(refused, Err(SandboxStoreError::InvalidPage));
    }
    assert_eq!(*application.calls.lock().unwrap(), asked);
    assert!(peer.sent().is_empty() && counted().is_empty());
}

#[tokio::test]
async fn a_search_of_all_agents_probes_before_it_reads() {
    let held = BTreeSet::from([AgentId("agent-held".into())]);
    let filter = AgentWorkDiscovery::new(&held, StartupWorkFilter::All);
    let rows = vec![doc! {"_id": "agent-b"}, doc! {"_id": "agent-a"}];
    for (due, found, observed) in [
        (true, ids(&["agent-b", "agent-a"]), "observed false"),
        (false, Vec::new(), "observed true"),
    ] {
        let peer = peer(due, rows.clone()).await;
        let (core, application) = (peer.store(), Application::default());
        // Active hints change nothing while no Agent has an owner.
        let source = source(&application, &core, None, true);
        let work = due_agent_work(&source, NOW, 7, filter).await;
        assert_eq!(work, Ok(found));
        assert_eq!(
            *application.calls.lock().unwrap(),
            ["known empty", observed]
        );
        let sent = peer.sent();
        if due {
            assert_eq!(names(&sent), ["find", "find", "aggregate"]);
            assert_eq!(sent[2].get_str("hint").ok(), Some("agents_due_work"));
            let pipeline = sent[2].get_array("pipeline").unwrap();
            assert!(pipeline.contains(&doc! {"$limit": 7_i64}.into()));
            assert!(format!("{pipeline:?}").contains("agent-held"));
            assert_eq!(counted(), ["agents", "row", "row", "complete"]);
        } else {
            assert_eq!(names(&sent), ["find", "find"]);
            assert!(counted().is_empty());
        }
    }
}

#[tokio::test]
async fn a_failed_search_is_not_an_empty_one() {
    let none = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&none, StartupWorkFilter::All);
    // A row without its ID.
    let broken = peer(true, vec![doc! {"_id": "agent-a"}, doc! {"_id": 7}]).await;
    let refusing = Peer::start(|command| match command.contains_key("find") {
        true => found(command, vec![doc! {"_id": 1}]),
        false => Some(doc! {"ok": 0, "code": 13_i32, "errmsg": "fixture failure"}),
    })
    .await;
    for (peer, read) in [
        (&broken, vec!["agents", "row", "row"]),
        (&refusing, vec!["agents"]),
    ] {
        let (core, application) = (peer.store(), Application::default());
        let source = source(&application, &core, None, false);
        match due_agent_work(&source, NOW, 7, filter).await {
            Err(SandboxStoreError::Corrupt(_)) => assert_eq!(read.len(), 3),
            Err(SandboxStoreError::Unavailable(text)) => {
                assert!(text.contains("fixture failure"));
                assert_eq!(read.len(), 1);
            }
            other => panic!("unexpected answer {other:?}"),
        }
        assert_eq!(counted(), read);
        assert_eq!(*application.calls.lock().unwrap(), ["known empty"]);
    }
}

#[tokio::test(start_paused = true)]
async fn an_owned_search_has_a_time_limit_only_with_hints() {
    const SLOW: ReadOwnedWork<Application> = |_, _, _, _| {
        Box::pin(async {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            Ok(Vec::new())
        })
    };
    assert_eq!(discovery_reader(None::<u8>, true), DiscoveryReader::Every);
    assert_eq!(discovery_reader(None::<u8>, false), DiscoveryReader::Every);
    assert_eq!(discovery_reader(Some(7), false), DiscoveryReader::Owned(7));
    assert_eq!(
        discovery_reader(Some(7), true),
        DiscoveryReader::OwnedInTime(7)
    );

    let none = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&none, StartupWorkFilter::All);
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/").await;
    let core = cma_core_store::CoreStore::new(client.unwrap().database("never_read"));
    let late = Err(SandboxStoreError::Unavailable(LATE.into()));
    for (hints_active, answer, calls) in [
        (true, late, vec!["known empty"]),
        (false, Ok(Vec::new()), vec!["known empty", "observed true"]),
    ] {
        let application = Application::default();
        let source = source(&application, &core, Some(SLOW), hints_active);
        assert_eq!(due_agent_work(&source, NOW, 7, filter).await, answer);
        assert_eq!(*application.calls.lock().unwrap(), calls);
    }
}

fn connection(agent: &str, sandbox: &str) -> AgentConnectionRecoveryCandidate {
    AgentConnectionRecoveryCandidate {
        agent_id: AgentId(agent.into()),
        sandbox_id: SandboxId(sandbox.into()),
        conversation_id: "conversation".into(),
        runtime_generation: 2,
        revision: 9,
        recovery_eligible: true,
        active_work: false,
        managed_context_eligible: true,
        managed_guidance_revision: 4,
    }
}

#[test]
fn a_connection_page_keeps_its_placement() {
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 2,
        buckets: &[3, 9],
        placement_revision: 4,
    };
    let after = |placement_revision| ScopedCursor {
        placement_revision,
        after: AgentId("agent-a".into()),
    };
    let page = connection_page(&scope, Some(&after(4)), 7).unwrap();
    assert_eq!((page.limit, page.cursor.as_deref()), (7, Some("agent-a")));
    let first = connection_page(&scope, None, MAX_PAGE_SIZE).unwrap();
    assert_eq!((first.limit, first.cursor), (MAX_PAGE_SIZE, None));
    for (cursor, limit) in [
        (Some(&after(3)), 7),
        (Some(&after(5)), 7),
        (Some(&after(4)), 0),
        (None, MAX_PAGE_SIZE + 1),
    ] {
        let refused = connection_page(&scope, cursor, limit);
        assert_eq!(refused, Err(SandboxStoreError::InvalidPage));
    }

    let items = vec![
        connection("agent-c", "sbx-2"),
        connection("agent-b", "sbx-1"),
    ];
    let placed = placed_connections(
        &scope,
        Page {
            items: items.clone(),
            next: Some("agent-b".into()),
        },
    );
    assert_eq!(
        placed.next,
        Some(ScopedCursor {
            placement_revision: 4,
            after: AgentId("agent-b".into())
        })
    );
    assert_eq!(placed.candidates.len(), 2);
    for (candidate, item) in placed.candidates.iter().zip(&items) {
        assert_eq!(&candidate.id, item);
        assert_eq!(candidate.sandbox_id, item.sandbox_id);
        assert_eq!(
            candidate.shard_id,
            sandbox_shard_id(item.sandbox_id.as_str())
        );
        assert_eq!(candidate.placement_revision, 4);
    }
    let last = placed_connections(
        &scope,
        Page {
            items: Vec::new(),
            next: None,
        },
    );
    assert!(last.candidates.is_empty() && last.next.is_none());
}

#[tokio::test]
async fn a_counter_needs_a_readable_agent() {
    let legacy = doc! {"_id": "agent-a", "document_schema_version": 1_i64};
    let with = |field: &str, value: Bson| {
        let mut row = legacy.clone();
        row.insert(field, value);
        row
    };
    let counter = "agent_command_admission_fence";
    let cases = [
        (None, Ok(None)),
        (Some(legacy.clone()), Ok(Some(0))),
        (Some(with(counter, Bson::Int64(6))), Ok(Some(6))),
        (Some(with(counter, Bson::Int64(-1))), Ok(None)),
        (Some(with(counter, Bson::Int32(6))), Ok(None)),
        // A segmented field in a row of the first format, beside a readable counter.
        (Some(with("agent_log_format", "other".into())), Err(())),
    ];
    for (row, expected) in cases {
        let rows = Vec::from_iter(row);
        let peer = Peer::start(move |command| found(command, rows.clone())).await;
        let id = AgentId("agent-a".into());
        let read = peer.store().agent_command_admission_generation(&id).await;
        match expected {
            Ok(generation) => assert_eq!(read, Ok(generation)),
            Err(()) => assert!(matches!(read, Err(SandboxStoreError::Corrupt(_)))),
        }
        let sent = peer.sent();
        assert_eq!(names(&sent), ["find"]);
        assert_eq!(
            sent[0].get_document("filter").unwrap(),
            &doc! {"_id": "agent-a"}
        );
        let read = sent[0].get_document("projection").unwrap();
        assert_eq!(read.len(), 5);
    }
}
