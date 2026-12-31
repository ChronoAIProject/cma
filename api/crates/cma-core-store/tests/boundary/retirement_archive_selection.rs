use std::collections::BTreeSet;

use cma_core_store::retirement_archive::{
    catalog::Policy,
    selection::{
        blocking_debt, join_resource, owned_rows, require_known_shape, require_own_creation,
        unknown_version, Closure, ResourceKind, ShapeChecks, StoredResource,
    },
    selection_rules::*,
    REFUSED,
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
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
        assert_eq!(owned_rows(policy, &closure()), filter, "{policy:?}");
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
    assert_eq!(
        unknown_version("agents", &shapes),
        doc! {"document_schema_version": {"$ne": 1_i64}}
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
