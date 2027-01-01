use std::{collections::BTreeSet, sync::Arc};

use super::{
    agent_log_legacy_proof::{agent_at, steps, FixtureReads},
    agent_worktree_recovery::{workspace, worktree},
    played_server::{self, page, refused, DATABASE},
    title_claims::first_turn,
};
use cma_core_store::{
    agent_log_storage::{scan_telemetry::Counters, QUARANTINE_FIELD},
    retirement_archive::{
        catalog::Policy,
        catalog_rules::{archive_policy_rows, PolicyRows},
        selection::{
            blocking_debt, join_resource, no_rows, other_version, owned_rows, read_resource,
            require_known_shape, require_own_creation, unknown_version, ArchivePort, Closure,
            ResourceKind, ShapeChecks, StoredResource,
        },
        selection_rules::*,
        Request, REFUSED,
    },
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind, Sandbox},
    WorkspaceId, WorktreeId,
};
use mongodb::bson::{doc, Document};

fn closure() -> Closure {
    Closure {
        sandbox: vec!["sbx_one".into()],
        owner: "owner".into(),
        agents: vec!["agt_one".into()],
        resources: vec!["agt_one".into(), "sbx_one".into()],
        commands: vec!["cmd_one".into()],
    }
}

fn any(path: &str, id: &str) -> Document {
    let mut clause = Document::new();
    clause.insert(path, doc! {"$in": [id]});
    clause
}

#[test]
fn every_policy_asks_only_for_rows_of_the_closure() {
    let nothing = doc! {"_id": {"$exists": false}};
    for (policy, filter) in [
        (
            Policy::Sandbox(&["sandbox_id"]),
            Some(doc! {"$or": [any("sandbox_id", "sbx_one")]}),
        ),
        (
            Policy::Agent(&["agent_id", "record.agent_id"]),
            Some(doc! {"$or": [any("agent_id", "agt_one"), any("record.agent_id", "agt_one")]}),
        ),
        (
            Policy::Command,
            Some(doc! {"$or": [
                {"$or": [any("command_id", "cmd_one")]},
                {"$or": [any("record.agent_id", "agt_one")]},
                {"$or": [any("record.resources.sandbox_id", "sbx_one")]},
            ]}),
        ),
        (Policy::Activity, None),
        (
            Policy::Documents,
            Some(doc! {"$or": [
                {"$and": [
                    {
                        "document_schema_version": 1_i64,
                        "owner_subject": "owner",
                        "record.metadata.owner_subject": "owner",
                    },
                    {"$or": [
                        any("record.metadata.origin_agent_id", "agt_one"),
                        any("record.runtime_author_agent_id", "agt_one"),
                    ]},
                ]},
                {"$and": [
                    {
                        "document_schema_version": 2_i64,
                        "audit_owner_subject": "owner",
                        "audit.metadata.owner_subject": "owner",
                    },
                    {"$or": [
                        any("audit.metadata.origin_agent_id", "agt_one"),
                        any("audit.runtime_author_agent_id", "agt_one"),
                    ]},
                ]},
            ]}),
        ),
        (
            Policy::Budget,
            Some(doc! {"$or": [
                {"$and": [
                    {"_id": {"$regex": r"\A(?:command|turn|request):"}},
                    {"$or": [
                        any("record.agent_id", "agt_one"),
                        any("record.hold.scope.agent_id", "agt_one"),
                    ]},
                ]},
                {"$expr": {"$and": [
                    {"$in": [
                        {"$arrayElemAt": [{"$split": ["$_id", ":"]}, 0]},
                        ["request-turn", "stop"],
                    ]},
                    {"$in": [{"$arrayElemAt": [{"$split": ["$_id", ":"]}, 1]}, ["agt_one"]]},
                ]}},
            ]}),
        ),
        (Policy::Independent, Some(nothing.clone())),
        (Policy::Empty, Some(nothing.clone())),
    ] {
        let selected = match archive_policy_rows(policy) {
            PolicyRows::Owned(rows) => Some(owned_rows(rows, &closure())),
            PolicyRows::Activity => None,
            PolicyRows::Nothing => Some(no_rows()),
        };
        assert_eq!(selected, filter, "{policy:?}");
    }
}

#[test]
fn the_debt_filter_finds_open_and_unclear_debts() {
    assert_eq!(
        blocking_debt("sbx_one"),
        doc! {"$expr": {"$or": [
            {"$ne": [{"$type": "$sandbox_id"}, "string"]},
            {"$eq": ["$sandbox_id", ""]},
            {"$and": [
                {"$eq": ["$sandbox_id", {"$literal": "sbx_one"}]},
                {"$or": [
                    {"$ne": [{"$type": "$status"}, "string"]},
                    {"$ne": ["$status", "settled"]},
                ]},
            ]},
        ]}}
    );
}

#[test]
fn only_a_known_deletion_record_passes() {
    let known = |row: &Document| match row.get_i64("document_schema_version") {
        Ok(3) => Err(REFUSED),
        _ => Ok(row.contains_key("audit")),
    };
    assert_eq!(require_known_shape(&doc! {"audit": {}}, known), Ok(()));
    assert_eq!(
        require_known_shape(&doc! {"record": {}}, known),
        Err(REFUSED)
    );
    assert_eq!(
        require_known_shape(&doc! {"audit": {}, "document_schema_version": 3_i64}, known),
        Err(REFUSED)
    );
}

#[test]
fn sandbox_rows_use_the_versions_of_the_application() {
    let shapes = ShapeChecks {
        unknown_sandbox: doc! {"document_schema_version": {"$nin": [1_i64, 2]}},
        known_deletion: |_| Ok(false),
    };
    assert_eq!(
        unknown_version("sandboxes", &shapes),
        shapes.unknown_sandbox
    );
    assert_eq!(unknown_version("agents", &shapes), other_version());
}

#[test]
fn a_version_is_compared_as_one_value() {
    // A plain `$ne` also accepts a list that contains the version.
    assert_eq!(
        other_version(),
        doc! {"$expr": {"$ne": ["$document_schema_version", 1_i64]}}
    );
}

#[test]
fn one_found_row_refuses_the_archive() {
    assert!(archive_rows_absent(false));
    assert!(!archive_rows_absent(true));
}

#[test]
fn every_kind_of_resource_has_its_collection() {
    for (kind, collection) in [
        (ResourceKind::Workspace, "workspaces"),
        (ResourceKind::Worktree, "worktrees"),
        (ResourceKind::Agent, "agents"),
    ] {
        assert_eq!(archive_resource_collection(kind), collection);
    }
}

#[test]
fn a_resource_joins_once_below_its_joined_parents() {
    assert!(archive_resource_accepted(true, None, None, true, 100_000));
    assert!(!archive_resource_accepted(true, None, None, true, 100_001));

    let mut ids = BTreeSet::from(["sbx_one".to_string()]);
    let resource =
        |sandbox: &str, workspace: Option<&str>, worktree: Option<&str>| StoredResource {
            sandbox: sandbox.into(),
            workspace: workspace.map(str::to_owned),
            worktree: worktree.map(str::to_owned),
            agent: None,
        };
    let own = resource("sbx_one", None, None);
    assert_eq!(join_resource(&mut ids, "sbx_one", "wsp_one", &own), Ok(()));
    let tree = resource("sbx_one", Some("wsp_one"), None);
    assert_eq!(join_resource(&mut ids, "sbx_one", "wtr_one", &tree), Ok(()));
    for (id, refused) in [
        ("wsp_one", own),
        ("wsp_two", resource("sbx_two", None, None)),
        ("wtr_two", resource("sbx_one", Some("wsp_nine"), None)),
        (
            "agt_one",
            resource("sbx_one", Some("wsp_one"), Some("wtr_nine")),
        ),
        ("wtr_self", resource("sbx_one", Some("wtr_self"), None)),
    ] {
        let mut ids = ids.clone();
        assert_eq!(
            join_resource(&mut ids, "sbx_one", id, &refused),
            Err(REFUSED),
            "{id}"
        );
    }
}

#[test]
fn a_creation_entry_names_the_resources_of_its_agent() {
    let agent = super::retained_decisions::agent();
    let entry = |seq, workspace: &WorkspaceId, worktree: &WorktreeId| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: workspace.clone(),
            worktree_id: worktree.clone(),
        },
    };
    let (workspace, worktree) = (&agent.workspace_id, agent.creation_worktree_id());
    let own = entry(1, workspace, worktree);
    assert_eq!(require_own_creation(&own, &agent), Ok(()));
    for refused in [
        entry(2, workspace, worktree),
        entry(1, &WorkspaceId("wsp_other".into()), worktree),
        entry(1, workspace, &WorktreeId("wtr_other".into())),
    ] {
        assert_eq!(
            require_own_creation(&refused, &agent),
            Err(SandboxStoreError::Conflict)
        );
    }
}

/// The application of an archive. These cases read no Sandbox and no request.
struct Rows;

impl ArchivePort for Rows {
    type Reads = FixtureReads;

    fn read_sandbox(&self, _: &Document) -> Result<Sandbox, &'static str> {
        unreachable!("no Sandbox is read")
    }
    fn require_accepted(&self, _: &Document, _: &Request, _: &[u8]) -> Result<(), &'static str> {
        unreachable!("no request is checked")
    }
    fn scan_counters(&self) -> Arc<Counters> {
        Arc::default()
    }
}

#[tokio::test]
async fn a_resource_is_read_as_its_own_kind() {
    let (client, server) = played_server::start().await;
    let database = client.database(DATABASE);
    let mut session = client.start_session().await.unwrap();
    let (workspace, worktree) = (workspace(), worktree());
    let rows = [
        workspace_document(&workspace).unwrap(),
        worktree_document(&worktree).unwrap(),
    ];
    let mut read = async |kind: ResourceKind, row: &Document| {
        read_resource(&Rows, &database, kind, row, &mut session).await
    };
    let found = read(ResourceKind::Workspace, &rows[0]).await.unwrap();
    assert_eq!(
        found,
        StoredResource {
            sandbox: workspace.sandbox_id.to_string(),
            workspace: None,
            worktree: None,
            agent: None,
        }
    );
    let found = read(ResourceKind::Worktree, &rows[1]).await.unwrap();
    assert_eq!(
        found,
        StoredResource {
            sandbox: worktree.sandbox_id.to_string(),
            workspace: Some(worktree.workspace_id.to_string()),
            worktree: None,
            agent: None,
        }
    );
    // A row of the other kind is refused, and neither kind reads anything else.
    assert_eq!(read(ResourceKind::Workspace, &rows[1]).await, Err(REFUSED));
    assert_eq!(read(ResourceKind::Worktree, &rows[0]).await, Err(REFUSED));
    assert!(steps(&server).is_empty());
}

#[tokio::test]
async fn a_quarantined_or_damaged_log_refuses_the_archive() {
    assert!(archive_agent_log_open(false));
    assert!(!archive_agent_log_open(true));

    let (client, server) = played_server::start().await;
    let database = client.database(DATABASE);
    let mut session = client.start_session().await.unwrap();
    let agent = agent_at(5);
    let log = first_turn(&agent);
    let mut read = async |row: &Document, log: Document| {
        server.lock().unwrap().finds.clear();
        server.lock().unwrap().find("agent_log", log);
        let read = read_resource(&Rows, &database, ResourceKind::Agent, row, &mut session).await;
        (read, steps(&server))
    };
    let row = doc! {"last": 5_i64};
    let (found, asked) = read(&row, page(log.clone())).await;
    assert_eq!(
        found,
        Ok(StoredResource {
            sandbox: agent.sandbox_id.to_string(),
            workspace: Some(agent.workspace_id.to_string()),
            worktree: Some(agent.worktree_id.to_string()),
            agent: Some(agent.id.to_string()),
        })
    );
    assert_eq!(asked, ["find agent_log out"]);

    let mut elsewhere = agent.clone();
    elsewhere.workspace_id = WorkspaceId("wsp_other".into());
    for damaged in [
        page(log[..4].to_vec()),
        page(log[1..].to_vec()),
        page(first_turn(&elsewhere)),
        refused(),
    ] {
        assert_eq!(read(&row, damaged).await.0, Err(REFUSED));
    }
    // A quarantined log is not even read.
    let mut quarantined = row;
    quarantined.insert(QUARANTINE_FIELD, doc! {"format": 1_i64});
    let (refused, asked) = read(&quarantined, page(log)).await;
    assert_eq!(refused, Err(REFUSED));
    assert!(asked.is_empty());
}
